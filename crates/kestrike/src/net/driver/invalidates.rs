//! The driver's index of its sent pending invalidates by key and interval: each table entry whose INVALIDATE an engine call sent and whose operation has no terminal yet stands in the chain of the bucket its key and interval hash to. A turn's deferral test and its match of an INVALIDATED each read one chain.
//!
//! Invariants owned by this module:
//!
//! - BOUNDED: the buckets and one link for each table entry stand in room that [`Invalidates::room`] reserved for them, [`Invalidates::bytes`] of them, which the driver's build charges, each by one reservation that returns the allocator's refusal. [`Invalidates::new`] fills them into that room, and no later call allocates. The bucket count never changes and a filed entry never moves to another bucket, so nothing grows and nothing is hashed again.
//! - UNSEEDED: an entry's bucket is a fixed function of its key and interval, so equal histories file alike in every run.
//! - ONE PLACE AN ENTRY: an entry is filed at most once, in the chain of the bucket its link names, and a chain holds exactly the filed entries of its bucket, each once. [`Invalidates::unfile`] of an entry that is not filed changes nothing.
//! - ENTRIES, NO KEYS: the index holds entry numbers. [`Invalidates::filed`] yields every filed entry of one bucket, those of other keys that share the bucket among them, and its caller compares the key and the interval of the record each entry names. Several entries of one key and interval can stand in one chain, and a lookup yields them all. The index bounds their number by nothing: that each stands at an endpoint of its own rests on the driver's deferral test and its read of `Router::moved_from`.

use std::collections::TryReserveError;

/// No entry: the end of a chain, and the bucket of an entry that is not filed. No table entry bears this number, since a table of `u32` entries ends below it, and no bucket does, since [`buckets`] gives at most `1 << 31`.
const NONE: u32 = u32::MAX;

/// Where a filed entry stands: its bucket and the next entry of that bucket's chain.
#[derive(Debug, Clone, Copy)]
struct Link {
    /// The bucket the entry is filed under; [`NONE`] while it is not filed.
    bucket: u32,
    /// The next entry of the chain; [`NONE`] at its end.
    next: u32,
}

/// The buckets of an index over `entries` table entries: the next power of two at or above the count and at most `1 << 31`, so every bucket number stands below [`NONE`]. A full index holds at most one entry a bucket on average up to `1 << 31` entries, and under two above.
fn buckets(entries: u32) -> usize {
    (entries as usize).next_power_of_two().min(1 << 31)
}

/// The sent pending invalidates of a driver's table, by key and interval.
pub(super) struct Invalidates {
    /// Each bucket's first filed entry, or [`NONE`]. A power of two in length.
    heads: Box<[u32]>,
    /// The link of each table entry, by entry number.
    links: Box<[Link]>,
    /// The entries filed.
    filed: u32,
}

/// The room of an index's buckets and links, reserved ahead of the index and holding none: what [`Invalidates::room`] gives and [`Invalidates::new`] fills.
pub(super) struct Room {
    heads: Vec<u32>,
    links: Vec<Link>,
    /// The table entries the index is over.
    entries: u32,
}

impl Room {
    /// The buckets and the links the room holds room for.
    #[cfg(test)]
    pub(super) fn capacities(&self) -> [usize; 2] {
        [self.heads.capacity(), self.links.capacity()]
    }

    /// The buckets and the links the room holds: none, since the index's build writes them.
    #[cfg(test)]
    pub(super) fn lens(&self) -> [usize; 2] {
        [self.heads.len(), self.links.len()]
    }
}

impl Invalidates {
    /// The bytes an index over `entries` table entries allocates.
    pub(super) fn bytes(entries: u32) -> usize {
        (buckets(entries).saturating_mul(size_of::<u32>()))
            .saturating_add((entries as usize).saturating_mul(size_of::<Link>()))
    }

    /// Room for an index over `entries` table entries: two reservations, of exactly the buckets and of exactly the links.
    ///
    /// # Errors
    ///
    /// The allocator's refusal of the buckets or of the links, with nothing kept.
    pub(super) fn room(entries: u32) -> Result<Room, TryReserveError> {
        let (mut heads, mut links) = (Vec::new(), Vec::new());
        heads.try_reserve_exact(buckets(entries))?;
        links.try_reserve_exact(entries as usize)?;
        Ok(Room {
            heads,
            links,
            entries,
        })
    }

    /// An index with none filed, its buckets and links filled into `room`, where they become the index's boxed slices as they stand.
    pub(super) fn new(room: Room) -> Self {
        let Room {
            mut heads,
            mut links,
            entries,
        } = room;
        let unfiled = Link {
            bucket: NONE,
            next: NONE,
        };
        heads.resize(buckets(entries), NONE);
        links.resize(entries as usize, unfiled);
        Self {
            heads: heads.into_boxed_slice(),
            links: links.into_boxed_slice(),
            filed: 0,
        }
    }

    /// The bucket of `key` and the interval `low..=high`: each word of the three passes through one multiplication, and the bucket is the top bits of the last product, which every bit of every word reaches.
    fn bucket(&self, key: &[u8; 32], low: u64, high: u64) -> u32 {
        let (words, _) = key.as_chunks::<8>();
        let words = words.iter().map(|word| u64::from_le_bytes(*word));
        let mixed = words.chain([low, high]).fold(0u64, |mixed, word| {
            (mixed.rotate_left(5) ^ word).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        });
        let bits = self.heads.len().trailing_zeros();
        mixed.rotate_left(bits) as u32 & (self.heads.len() - 1) as u32
    }

    /// Files `entry`, a table entry that is not filed, under `key` and the interval `low..=high`, at the head of its bucket's chain.
    pub(super) fn file(&mut self, entry: u32, key: &[u8; 32], low: u64, high: u64) {
        let bucket = self.bucket(key, low, high);
        let link = &mut self.links[entry as usize];
        debug_assert_eq!(link.bucket, NONE, "entry {entry} is filed once");
        *link = Link {
            bucket,
            next: self.heads[bucket as usize],
        };
        self.heads[bucket as usize] = entry;
        self.filed += 1;
    }

    /// Takes `entry` out of its bucket's chain, which it walks from the chain's head to the entry, so the first filed of a chain costs the chain's length and a pass that ends a chain of `n` entries first filed first reads about `n * (n - 1) / 2` links. An entry that is not filed is left as it is, at the cost of one read of its link, and an index with nothing filed reads no link: the driver's step pass calls this for each operation that holds no sent pending invalidate.
    pub(super) fn unfile(&mut self, entry: u32) {
        if self.filed == 0 {
            return;
        }
        let Link { bucket, next } = self.links[entry as usize];
        if bucket == NONE {
            return;
        }
        // ONE PLACE AN ENTRY: the chain of the entry's bucket holds it, so the walk meets it ahead of the chain's end.
        let head = &mut self.heads[bucket as usize];
        if *head == entry {
            *head = next;
        } else {
            let mut before = *head;
            while self.links[before as usize].next != entry {
                before = self.links[before as usize].next;
            }
            self.links[before as usize].next = next;
        }
        self.links[entry as usize].bucket = NONE;
        self.filed -= 1;
    }

    /// Every filed entry of the bucket of `key` and the interval `low..=high`, the last filed first: each filed entry of that key and interval, and each of another that shares the bucket.
    pub(super) fn filed(
        &self,
        key: &[u8; 32],
        low: u64,
        high: u64,
    ) -> impl Iterator<Item = u32> + '_ {
        let mut at = self.heads[self.bucket(key, low, high) as usize];
        std::iter::from_fn(move || {
            let entry = (at != NONE).then_some(at)?;
            at = self.links[entry as usize].next;
            Some(entry)
        })
    }

    /// The entries filed.
    pub(super) fn len(&self) -> u32 {
        self.filed
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;
    use crate::storage::seeded::SplitMix64;

    /// What an entry is filed under: a key and an interval.
    type Filed = ([u8; 32], u64, u64);

    /// An index over `entries` table entries with none filed, whose room the allocator gives.
    fn empty(entries: u32) -> Invalidates {
        Invalidates::new(
            Invalidates::room(entries).expect("the allocator gives the index its room"),
        )
    }

    /// The `n`-th key and interval of a history's pool: keys that differ in their first byte alone, in their last byte alone or in both, under one of two intervals.
    fn pooled(n: u64) -> Filed {
        let mut key = [0; 32];
        key[0] = (n % 3) as u8;
        key[31] = (n / 3 % 3) as u8;
        (key, n / 9 % 2, 9)
    }

    /// The entries a lookup of `filed` yields, in the chain's order.
    fn chain(index: &Invalidates, filed: &Filed) -> Vec<u32> {
        index.filed(&filed.0, filed.1, filed.2).collect()
    }

    /// Holds `index` to `model`, which keeps what each filed entry was filed under: the count is the model's; a lookup of a filed entry's key and interval yields that entry once; and every entry a lookup yields is filed, is yielded once, and stands in the one chain its own key and interval look up, so no entry stands in two chains and no chain keeps an entry that left.
    fn held(index: &Invalidates, model: &BTreeMap<u32, Filed>, pool: u64) {
        assert_eq!(index.len() as usize, model.len(), "the count of the filed");
        for (entry, filed) in model {
            let found = chain(index, filed);
            let times = found.iter().filter(|at| *at == entry).count();
            assert_eq!(times, 1, "entry {entry} in {found:?}");
        }
        for n in 0..pool {
            let found = chain(index, &pooled(n));
            for (place, entry) in found.iter().enumerate() {
                let own = model.get(entry).expect("a yielded entry is filed");
                assert!(!found[..place].contains(entry), "{entry} twice");
                assert_eq!(chain(index, own), found, "entry {entry}'s own chain");
            }
        }
    }

    /// One seeded history over an index of `entries` entries and a pool of `pool` keys and intervals. It files every entry first, so the index is full, and then each step takes a filed entry out or files a free one under a drawn member of the pool, one draw of a free entry in eight taking it out though it is not filed, and looks one drawn member up. The index is held to the model at the full index and behind every step. The index allocates [`Invalidates::bytes`] at its build and nothing in the history's files, unfiles and drawn lookups.
    fn history(seed: u64, entries: u32, pool: u64, steps: u32) {
        let mut draws = SplitMix64::new(seed);
        let before = crate::instrument::allocated_bytes();
        let mut index = empty(entries);
        let built = crate::instrument::allocated_bytes() - before;
        assert_eq!(built, Invalidates::bytes(entries), "the build's bytes");
        let mut model = BTreeMap::new();
        let allocations = crate::instrument::allocations();
        for step in 0..entries + steps {
            let churn = step >= entries;
            let entry = if churn {
                draws.below(u64::from(entries)) as u32
            } else {
                step
            };
            if model.contains_key(&entry) || (churn && draws.below(8) == 0) {
                index.unfile(entry);
                model.remove(&entry);
            } else {
                let (key, low, high) = pooled(draws.below(pool));
                index.file(entry, &key, low, high);
                crate::instrument::unmeasured(|| model.insert(entry, (key, low, high)));
            }
            let (key, low, high) = pooled(draws.below(pool));
            assert!(index.filed(&key, low, high).count() <= model.len());
            if churn || step + 1 == entries {
                crate::instrument::unmeasured(|| held(&index, &model, pool));
            }
        }
        let allocated = crate::instrument::allocations() - allocations;
        assert_eq!(allocated, 0, "a file, an unfile or a lookup allocated");
    }

    /// Seeded histories of files and unfiles hold the index to a model of what each entry is filed under: indexes of one entry to 64, each full at its start, under pools smaller and larger than their buckets, so chains hold several keys, several entries of one key and interval, and entries used again under another key.
    #[test]
    fn seeded_histories_hold_the_index_to_a_model_of_the_filed_entries() {
        for (seed, entries, pool) in [
            (0x1D01, 1, 4),
            (0x1D02, 2, 18),
            (0x1D03, 3, 2),
            (0x1D04, 5, 18),
            (0x1D05, 8, 3),
            (0x1D06, 8, 18),
            (0x1D07, 64, 18),
            (0x1D08, 64, 6),
        ] {
            history(seed, entries, pool, 600);
        }
    }

    /// Three entries of one key and interval stand in one chain, the last filed first. Taking out the one inside the chain keeps the two around it, taking out the first keeps the last, and an entry that left is filed again under another key and found there.
    #[test]
    fn a_removal_inside_a_chain_keeps_the_entries_around_it_and_an_entry_is_used_again() {
        let (one, other) = (pooled(0), pooled(4));
        let mut index = empty(4);
        for entry in [0, 1, 2] {
            index.file(entry, &one.0, one.1, one.2);
        }
        assert_eq!(chain(&index, &one), [2, 1, 0]);
        index.unfile(1);
        assert_eq!(chain(&index, &one), [2, 0]);
        index.unfile(1);
        assert_eq!((chain(&index, &one), index.len()), (vec![2, 0], 2));
        index.unfile(2);
        assert_eq!(chain(&index, &one), [0]);
        index.file(1, &other.0, other.1, other.2);
        assert!(chain(&index, &other).contains(&1) && chain(&index, &one).contains(&0));
        assert_eq!(index.len(), 2);
    }

    /// The bytes of an index, worked by hand: four for each bucket, of which there are the next power of two at or above the entries, no row reaching the cap of `1 << 31`, and eight for each entry's link.
    #[test]
    fn an_index_takes_four_bytes_a_bucket_and_eight_an_entry() {
        for (entries, bytes) in [
            (1, 4 + 8),
            (6, 8 * 4 + 6 * 8),
            (64, 64 * 4 + 64 * 8),
            (65, 128 * 4 + 65 * 8),
            (4_096, 4_096 * 4 + 4_096 * 8),
        ] {
            assert_eq!(Invalidates::bytes(entries), bytes, "{entries} entries");
        }
    }

    /// Every byte of a key and of an interval's two bounds reaches the bucket. For each of the 48 bytes, an index of 256 entries takes one entry for each value of that byte, with every other byte at seven: the 256 entries stand in more than 128 chains. Buckets drawn at random would give about 162 chains, 256 × (1 − 1/e), and a bucket that left the byte out gives one.
    #[test]
    fn every_byte_of_a_key_and_an_interval_reaches_the_bucket() {
        for byte in 0..48 {
            let member = |n: u8| -> Filed {
                let mut bytes = [7; 48];
                bytes[byte] = n;
                let (words, _) = bytes.as_chunks::<8>();
                let (mut key, bound) = ([0; 32], |at: usize| u64::from_le_bytes(words[at]));
                key.copy_from_slice(&bytes[..32]);
                (key, bound(4), bound(5))
            };
            let mut index = empty(256);
            for n in 0..=255 {
                let (key, low, high) = member(n);
                index.file(u32::from(n), &key, low, high);
            }
            let chains: BTreeSet<u32> = (0..=255)
                .filter_map(|n| chain(&index, &member(n)).first().copied())
                .collect();
            assert!(chains.len() > 128, "byte {byte}: {} chains", chains.len());
        }
    }
}
