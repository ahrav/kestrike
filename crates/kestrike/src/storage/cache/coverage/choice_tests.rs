//! The two homes of a key follow its first two words, a key keeps the page that holds it, and a key new to both
//! homes takes the one with fewer entries: pages that one home a key saturates fill to 0.95 of their room.

use std::num::NonZeroU16;

use super::super::super::seeded::SplitMix64;
use super::choice::{home_for, pages_of};
use super::{ENTRY_LEN, Entry, Interval, Limits, entry_key, merged, page_len, page_of};
use crate::failover::records::CoveragePage;
use crate::storage::CacheVersion;

fn pages(count: u16) -> NonZeroU16 {
    NonZeroU16::new(count).expect("a shard has a page")
}

/// The key whose first word is `first` and whose second is `second`, both little-endian, over a fixed tail.
fn key_of(first: u64, second: u64) -> [u8; 32] {
    let mut key = [0xA5; 32];
    key[..8].copy_from_slice(&first.to_le_bytes());
    key[8..16].copy_from_slice(&second.to_le_bytes());
    key
}

fn drawn(rng: &mut SplitMix64) -> [u8; 32] {
    let mut key = [0; 32];
    for word in key.as_chunks_mut::<8>().0 {
        *word = rng.next_u64().to_le_bytes();
    }
    key
}

fn version(at: u64) -> Interval {
    Interval::new(CacheVersion(at), CacheVersion(at)).expect("one version is an interval")
}

fn entries_of(page: &CoveragePage) -> usize {
    page.entries.len() / ENTRY_LEN
}

fn holds(page: &CoveragePage, key: &[u8; 32]) -> bool {
    let (chunks, _) = page.entries.as_chunks::<ENTRY_LEN>();
    chunks.iter().any(|chunk| entry_key(chunk) == key)
}

/// The page a coverage write of `key` goes to under two homes, from the stored values alone.
fn two_homes(values: &[CoveragePage], key: &[u8; 32]) -> u16 {
    let count = pages(values.len() as u16);
    let homes = pages_of(key, count);
    let at = |home: u16| &values[usize::from(home)];
    let held = homes.map(|home| holds(at(home), key));
    homes[home_for(held, homes.map(|home| entries_of(at(home))))]
}

fn one_home(values: &[CoveragePage], key: &[u8; 32]) -> u16 {
    page_of(key, pages(values.len() as u16))
}

/// Writes `entry` on the page `rule` names, as one coverage write merges it.
fn cover(
    values: &mut [CoveragePage],
    rule: fn(&[CoveragePage], &[u8; 32]) -> u16,
    entry: Entry,
    limits: Limits,
) -> u16 {
    let page = rule(values, &entry.0);
    let at = usize::from(page);
    values[at] = merged(&values[at], entry, limits).expect("a written page decodes");
    page
}

/// `homes(first, second, count)` is worked by hand: `first mod count`, then `1 + second mod (count - 1)` pages on.
#[test]
fn the_homes_of_a_key_are_its_first_word_s_page_and_a_page_its_second_word_steps_to() {
    let homes = |first, second, count| pages_of(&key_of(first, second), pages(count));
    // 5 mod 3 = 2; 7 mod 2 = 1, so the step is 2 and (2 + 2) mod 3 = 1.
    assert_eq!(homes(5, 7, 3), [2, 1]);
    assert_eq!(homes(5, 6, 3), [2, 0]);
    // With two pages the step is always 1.
    assert_eq!(homes(4, 9, 2), [0, 1]);
    assert_eq!(homes(7, 9, 2), [1, 0]);
    assert_eq!(homes(u64::MAX, u64::MAX, 1), [0, 0]);
    // 4,799 mod 2,400 = 2,399, the last page: a step of 1 wraps to page 0, and 2,398 mod 2,399 = 2,398 steps
    // 2,399 pages on, to page 2,398.
    assert_eq!(homes(4_799, 0, 2_400), [2_399, 0]);
    assert_eq!(homes(4_799, 2_398, 2_400), [2_399, 2_398]);
    assert_eq!(homes(4_799, 2_399, 2_400), [2_399, 0]);
    // 2^16 = 1 mod 65,535, so 2^64 - 1 = 0 mod 65,535; 2^16 = 2 mod 65,534, so 2^64 - 1 = 15 mod 65,534.
    assert_eq!(homes(u64::MAX, u64::MAX, u16::MAX), [0, 16]);
}

#[test]
fn the_first_home_is_page_of_s_page_and_the_second_is_another_page() {
    let mut rng = SplitMix64::new(7);
    for count in [1, 2, 3, 16, 430, 2_400, u16::MAX] {
        let count = pages(count);
        for _ in 0..512 {
            let key = drawn(&mut rng);
            let [first, second] = pages_of(&key, count);
            assert_eq!(first, page_of(&key, count));
            assert!(second < count.get());
            assert_eq!(second == first, count.get() == 1);
        }
    }
}

#[test]
fn the_second_word_steps_the_second_home_through_every_other_page() {
    let (count, first) = (pages(7), 3);
    let mut reached: Vec<u16> = (0..6)
        .map(|second| pages_of(&key_of(u64::from(first), second), count))
        .map(|[home, other]| {
            assert_eq!(home, first);
            other
        })
        .collect();
    reached.sort_unstable();
    assert_eq!(reached, [0, 1, 2, 4, 5, 6]);
    assert_eq!(
        pages_of(&key_of(3, 6), count),
        pages_of(&key_of(3, 0), count)
    );
}

#[test]
fn a_key_keeps_the_home_that_holds_it_and_a_new_key_takes_the_home_with_fewer_entries() {
    for entries in [[0, 0], [9, 2], [2, 9]] {
        assert_eq!(home_for([true, false], entries), 0);
        assert_eq!(home_for([false, true], entries), 1);
        assert_eq!(home_for([true, true], entries), 0);
    }
    assert_eq!(home_for([false, false], [2, 9]), 0);
    assert_eq!(home_for([false, false], [9, 2]), 1);
    assert_eq!(home_for([false, false], [5, 5]), 0);
    assert_eq!(home_for([false, false], [0, 0]), 0);
}

/// 64 pages of 85 entries take 5,168 keys at 0.95 of their room, a mean of 80.75 a page. Under one home a page's
/// count spreads about 9 around that mean, so some page of the 64 passes 85 and its merge saturates it. Under two
/// homes the fullest page stands `ln ln 64 / ln 2 + O(1)`, a few entries, above the mean.
#[test]
fn two_homes_hold_0_95_of_the_room_of_evenly_spread_keys_where_one_home_saturates_a_page() {
    let (count, room) = (64, 85);
    let limits = Limits {
        intervals: 4,
        page_bytes: page_len(room),
    };
    let keys = count * room * 95 / 100;
    let fill = |rule| {
        let mut rng = SplitMix64::new(1);
        let mut values = vec![CoveragePage::default(); count];
        for _ in 0..keys {
            cover(&mut values, rule, (drawn(&mut rng), version(1)), limits);
        }
        values
    };
    let two = fill(two_homes);
    assert!(two.iter().all(|page| !page.saturated));
    assert!(two.iter().all(|page| entries_of(page) <= room));
    assert_eq!(two.iter().map(entries_of).sum::<usize>(), keys);
    let homed = (two.iter().zip(0u16..)).all(|(page, at)| {
        let (chunks, _) = page.entries.as_chunks::<ENTRY_LEN>();
        (chunks.iter()).all(|chunk| pages_of(entry_key(chunk), pages(count as u16)).contains(&at))
    });
    assert!(homed, "each entry stands on a home of its key");
    let one = fill(one_home);
    assert!(one.iter().any(|page| page.saturated));
}

#[test]
fn a_key_s_later_interval_joins_the_page_that_holds_its_first_though_its_other_home_holds_fewer() {
    let count = pages(3);
    let limits = Limits {
        intervals: 4,
        page_bytes: page_len(8),
    };
    let mut values = vec![CoveragePage::default(); 3];
    // Each key below has homes 0 and 1: its first word is 0 mod 3 and its second is even, a step of 1.
    let key = |n: u64| key_of(3 * n, 2 * n);
    assert_eq!(pages_of(&key(1), count), [0, 1]);
    // The tie goes to the first home, and the next key to the second, which then holds fewer.
    let mut put = |n: u64, at: u64| cover(&mut values, two_homes, (key(n), version(at)), limits);
    assert_eq!(
        [put(1, 1), put(2, 1), put(3, 1), put(4, 1), put(5, 1)],
        [0, 1, 0, 1, 0]
    );
    // Key 1 stands on page 0, which holds 3 entries to page 1's 2: an interval apart from its first stays there.
    assert_eq!(put(1, 9), 0);
    assert_eq!(values.iter().map(entries_of).collect::<Vec<_>>(), [4, 2, 0]);
    assert!(!holds(&values[1], &key(1)));
}
