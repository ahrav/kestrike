//! A miniature of the eviction domain: SIEVE over a sample of the keys, in a size scaled down by the sample's rate, whose misses say what miss ratio a domain that keeps that many units resident would give the lookups an owner serves.
//!
//! A key is sampled where a mix of its fingerprint lies at or below a limit, so a key is in the sample at every reference or at none, and a sample of one key in `2^shift` holds about that share of the objects and of the units a cache of any size keeps. A cache of the size's units shifted down by `shift`, given the sampled references alone, then evicts under the contention the whole cache meets, and each of its misses stands for `2^shift` (Waldspurger, Saemundsson, Ahmad and Park, *Cache Modeling and Optimization using Miniature Simulations*, USENIX ATC 2017, on the sampling of Waldspurger, Park, Garthwaite and Ahmad, *Efficient MRC Construction with SHARDS*, FAST 2015). The cache keeps the order of the eviction hand (Zhang et al., *SIEVE is Simpler than LRU*, NSDI 2024, Algorithm 1).
//!
//! The miniature's caller owns it and gives it each lookup's fingerprint and the units its object charges. One miniature answers for one size, the units a domain keeps resident, which lie below its volume's payload units by what the headroom, the clean reserve and the allocator's placement keep free; a caller that asks about several sizes holds one for each. A miniature reads no storage. It leaves out what the storage adds to the order: the residents a lease or an open publication retains, a count of residents that moves with the free runs, expiry, invalidation and a fill that never comes. It also evicts ahead of an object's entry, as the algorithm is written, where the storage's headroom evicts behind a fill's publication, so the storage's hand can rest on the newest resident and the miniature's cannot. Its answer is advice for sizing and no statement about a resident.
//!
//! Invariants owned by this module:
//!
//! - FIXED: [`Miniature::new`] allocates one entry for each unit of the scaled size, the most residents it holds since each charges a unit or more, and a table of twice as many places or more. [`Miniature::record`] allocates nothing.
//! - SIEVE: a sampled reference to a resident sets its visited bit and moves nothing. Any other sampled reference is a miss: the hand evicts until the object fits, from where it rests toward the head and from the head on to the tail, clearing each visited bit it passes and evicting the first resident it finds without one, then rests on that resident's neighbour toward the head, and the object enters at the head with its bit clear. An object above the scaled size is missed and not kept. With a shift of zero every key is sampled, so the miniature misses exactly where SIEVE in that many units misses.
//! - ESTIMATE: every reference is counted, sampled or not, and [`Miniature::misses`] is the sampled misses times `2^shift`, held to that count. The sample holds more or fewer of the often-referenced keys than its share, and so more or fewer references than its share, nearly all of them hits; the misses against the count of every reference leave that excess out, which is the correction the sampling paper makes to its sampled counts.

/// The multiplier that mixes a fingerprint ahead of the sampling test and the table's probe: the odd integer nearest `2^64` over the golden ratio, so the product's high bits read every bit of the fingerprint.
const MIX: u64 = 0x9E37_79B9_7F4A_7C15;

/// No entry: a vacant place of the table, the end of a list, a hand at rest past the head.
const VACANT: u32 = u32::MAX;

/// The most units a scaled size holds: one entry each, numbered in a `u32` with [`VACANT`] apart.
const SCALED_MAX: u64 = 1 << 30;

/// One entry: a resident of the miniature with its neighbours in the order, or a free entry chained through `older`.
#[derive(Debug, Clone, Copy)]
struct Resident {
    fingerprint: u64,
    /// The units the resident charges, one or more.
    units: u32,
    /// The neighbour toward the head, [`VACANT`] at the head.
    newer: u32,
    /// The neighbour toward the tail, [`VACANT`] at the tail.
    older: u32,
    visited: bool,
}

/// The miniature of one size; the module documentation states its rule.
#[derive(Debug)]
pub struct Miniature {
    /// A key is sampled where its mix is at or below this: `u64::MAX` shifted down by `shift`.
    limit: u64,
    /// One sampled key stands for `2^shift` keys.
    shift: u32,
    /// The size in units, shifted down.
    capacity: u64,
    /// The units the residents charge, at most `capacity`.
    used: u64,
    entries: Box<[Resident]>,
    /// Open addressing from the mix's low bits: the entry of the resident at each place, or [`VACANT`].
    table: Box<[u32]>,
    /// The first free entry.
    free: u32,
    head: u32,
    tail: u32,
    /// The resident the next eviction examines first, or [`VACANT`] for the tail.
    hand: u32,
    /// The sampled references that found no resident.
    misses: u64,
    /// Every reference recorded, sampled or not.
    references: u64,
}

impl Miniature {
    /// The miniature of a domain that keeps `units` units resident, sampling one key in `2^shift`, or `None` where the scaled size, `units` shifted down by `shift`, is zero or above `2^30`, or the shift is above 63.
    ///
    /// The scaled size is the miniature's memory and its resolution: it holds that many entries, and it answers for the whole size only where it holds many objects.
    pub fn new(units: u64, shift: u32) -> Option<Self> {
        let capacity = units.checked_shr(shift)?;
        if capacity == 0 || capacity > SCALED_MAX {
            return None;
        }
        let count = capacity as usize;
        let entries = (1..=count as u32).map(|next| Resident {
            fingerprint: 0,
            units: 0,
            newer: VACANT,
            older: if next as usize == count { VACANT } else { next },
            visited: false,
        });
        Some(Self {
            limit: u64::MAX >> shift,
            shift,
            capacity,
            used: 0,
            entries: entries.collect(),
            table: vec![VACANT; (2 * count).next_power_of_two()].into_boxed_slice(),
            free: 0,
            head: VACANT,
            tail: VACANT,
            hand: VACANT,
            misses: 0,
            references: 0,
        })
    }

    /// Records one lookup of the key of `fingerprint`, whose object charges `units`; an object of no unit charges one. A sampled key's lookup is a hit on its resident or a miss that enters it, as the module documentation states.
    pub fn record(&mut self, fingerprint: u64, units: u32) {
        self.references += 1;
        let mix = fingerprint.wrapping_mul(MIX);
        if mix > self.limit {
            return;
        }
        let entry = self.table[self.probe(fingerprint, mix)];
        if entry != VACANT {
            self.entries[entry as usize].visited = true;
            return;
        }
        self.misses += 1;
        let units = units.max(1);
        if u64::from(units) > self.capacity {
            return;
        }
        while self.used + u64::from(units) > self.capacity {
            self.evict();
        }
        // The residents charge less than the scaled size and a unit or more each, so an entry is free.
        let entry = self.free;
        self.free = self.entries[entry as usize].older;
        self.entries[entry as usize] = Resident {
            fingerprint,
            units,
            newer: VACANT,
            older: self.head,
            visited: false,
        };
        match self.head {
            VACANT => self.tail = entry,
            head => self.entries[head as usize].newer = entry,
        }
        self.head = entry;
        // An eviction moves residents between places, so the place is probed behind the last one.
        let place = self.probe(fingerprint, mix);
        self.table[place] = entry;
        self.used += u64::from(units);
    }

    /// Every lookup recorded, sampled or not.
    pub fn references(&self) -> u64 {
        self.references
    }

    /// The lookups, of those recorded, that a domain of the miniature's size would have missed, as the sample estimates it: the sampled misses times `2^shift`, held to the count of lookups.
    pub fn misses(&self) -> u64 {
        let scaled = u128::from(self.misses) << self.shift;
        scaled.min(u128::from(self.references)) as u64
    }

    /// The place of the resident of `fingerprint` in the table, or the vacant place its probe ends at. The table holds twice the entries or more, so a place is vacant and the probe ends.
    fn probe(&self, fingerprint: u64, mix: u64) -> usize {
        let mask = self.table.len() - 1;
        let mut place = mix as usize & mask;
        loop {
            let entry = self.table[place];
            if entry == VACANT || self.entries[entry as usize].fingerprint == fingerprint {
                return place;
            }
            place = (place + 1) & mask;
        }
    }

    /// Evicts one resident: the first without a visited bit from the hand toward the head and on from the tail, with each bit the hand passes cleared. A resident stands, since the caller's object did not fit beside the residents.
    fn evict(&mut self) {
        let mut at = if self.hand == VACANT {
            self.tail
        } else {
            self.hand
        };
        while self.entries[at as usize].visited {
            self.entries[at as usize].visited = false;
            at = match self.entries[at as usize].newer {
                VACANT => self.tail,
                newer => newer,
            };
        }
        let Resident {
            fingerprint,
            units,
            newer,
            older,
            ..
        } = self.entries[at as usize];
        self.hand = newer;
        match newer {
            VACANT => self.head = older,
            newer => self.entries[newer as usize].older = older,
        }
        match older {
            VACANT => self.tail = newer,
            older => self.entries[older as usize].newer = newer,
        }
        self.used -= u64::from(units);
        self.vacate(self.probe(fingerprint, fingerprint.wrapping_mul(MIX)));
        self.entries[at as usize].older = self.free;
        self.free = at;
    }

    /// Empties the table's `place` and moves each resident behind it whose probe crossed it one hole back, so every resident still stands between its home and the first vacant place.
    fn vacate(&mut self, place: usize) {
        let mask = self.table.len() - 1;
        let mut hole = place;
        let mut probe = place;
        loop {
            probe = (probe + 1) & mask;
            let entry = self.table[probe];
            if entry == VACANT {
                break;
            }
            let home = self.entries[entry as usize].fingerprint.wrapping_mul(MIX) as usize & mask;
            // The resident's probe passes the hole where the hole is no farther from `probe` than its home is.
            if (probe.wrapping_sub(home) & mask) >= (probe.wrapping_sub(hole) & mask) {
                self.table[hole] = entry;
                hole = probe;
            }
        }
        self.table[hole] = VACANT;
    }
}

#[cfg(test)]
mod tests {
    use super::super::seeded::SplitMix64;
    use super::*;

    /// The misses of SIEVE in `capacity` units over `lookups`, each a key and its units, written as one list from the tail to the head with no table, link or free entry of the miniature's.
    fn sieve_misses(capacity: u64, lookups: &[(u64, u32)]) -> u64 {
        let mut order: Vec<(u64, u32, bool)> = Vec::new();
        // The index of the resident the next eviction examines first, or `None` for the tail.
        let mut hand = None;
        let (mut used, mut misses) = (0, 0);
        for &(key, units) in lookups {
            if let Some(resident) = order.iter_mut().find(|resident| resident.0 == key) {
                resident.2 = true;
                continue;
            }
            misses += 1;
            if u64::from(units) > capacity {
                continue;
            }
            while used + u64::from(units) > capacity {
                let mut at = hand.unwrap_or(0);
                while order[at].2 {
                    order[at].2 = false;
                    at = (at + 1) % order.len();
                }
                used -= u64::from(order.remove(at).1);
                // The neighbour toward the head moved down to `at`; behind an evicted head no resident stands there.
                hand = (at < order.len()).then_some(at);
            }
            order.push((key, units, false));
            used += u64::from(units);
        }
        misses
    }

    /// `count` lookups over `keys` keys, the low keys drawn far more often than the high ones, each key with a drawn fingerprint and, where `mixed`, the charge its number gives of 3, 4, 59 and 2 units, else one unit.
    fn lookups(seed: u64, keys: u64, count: usize, mixed: bool) -> Vec<(u64, u32)> {
        let mut draws = SplitMix64::new(seed);
        let prints: Vec<u64> = (0..keys).map(|_| draws.next_u64()).collect();
        (0..count)
            .map(|_| {
                let key = (draws.below(keys) * draws.below(keys) / keys) as usize;
                let units = if mixed { [3, 4, 59, 2][key % 4] } else { 1 };
                (prints[key], units)
            })
            .collect()
    }

    fn misses_of(units: u64, shift: u32, lookups: &[(u64, u32)]) -> u64 {
        let mut miniature = Miniature::new(units, shift).expect("the scaled size holds an entry");
        for &(fingerprint, units) in lookups {
            miniature.record(fingerprint, units);
        }
        assert_eq!(miniature.references(), lookups.len() as u64);
        miniature.misses()
    }

    /// With every key sampled the miniature misses exactly where SIEVE misses, at sizes from one unit to more than the keys charge, for objects of one unit and of mixed charges. A miniature that moved a hit to the head, that started each eviction at the tail, that kept a visited bit the hand passed, or that lost a resident's place when a neighbour left the table misses elsewhere.
    #[test]
    fn a_miniature_of_every_key_misses_where_sieve_misses() {
        for seed in 1..=3 {
            for mixed in [false, true] {
                let lookups = lookups(seed, 300, 20_000, mixed);
                for units in [1, 2, 5, 59, 64, 300, 2_000, 8_000] {
                    assert_eq!(
                        misses_of(units, 0, &lookups),
                        sieve_misses(units, &lookups),
                        "seed {seed}, mixed {mixed}, {units} units"
                    );
                }
            }
        }
    }

    /// One key in eight is sampled, and a sampled key at each of its lookups: of 80,000 keys looked up twice in a size that holds them all, the sampled ones each miss once and stand for eight, 10,000 in expectation and within seven standard deviations of it, 655; a third lookup of every key misses nothing. A miniature that sampled by the lookup and not by the key misses again in each pass.
    #[test]
    fn the_sampled_keys_are_their_share_and_miss_once() {
        let mut draws = SplitMix64::new(0x5A3E);
        let prints: Vec<(u64, u32)> = (0..80_000).map(|_| (draws.next_u64(), 1)).collect();
        let mut miniature = Miniature::new(16_384 << 3, 3).expect("16,384 entries");
        for _ in 0..2 {
            for &(fingerprint, units) in &prints {
                miniature.record(fingerprint, units);
            }
        }
        let twice = miniature.misses();
        assert_eq!(twice % 8, 0);
        assert!((twice / 8).abs_diff(10_000) <= 655, "{twice} misses");
        for &(fingerprint, units) in &prints {
            miniature.record(fingerprint, units);
        }
        assert_eq!(miniature.misses(), twice);
        assert_eq!(miniature.references(), 240_000);
    }

    /// A miniature of one key in four stays near the miniature of every key: over 600,000 lookups of 40,000 keys of mixed charges in 160,000 units, a quarter of what the keys charge, the two miss counts differ by less than five lookups in a hundred on each of five seeds, whose greatest difference is 2.5 in a hundred of about 51 missed. A miniature that kept the whole size for its sample, or that counted a sampled miss as one lookup, differs by more than thirty.
    #[test]
    fn a_sampled_miniature_stays_near_the_whole_one() {
        for seed in 1..=5 {
            let lookups = lookups(seed, 40_000, 600_000, true);
            let whole = misses_of(160_000, 0, &lookups);
            let sampled = misses_of(160_000, 2, &lookups);
            assert!(
                whole.abs_diff(sampled) * 100 < 5 * lookups.len() as u64,
                "seed {seed}: {whole} misses of every key, {sampled} of the sample"
            );
        }
    }

    /// A scaled size of no unit, one above `2^30` units and a shift of 64 have no miniature; the least and the greatest scaled size have one.
    #[test]
    fn a_scaled_size_outside_the_entries_is_refused() {
        assert!(Miniature::new(0, 0).is_none());
        assert!(Miniature::new(7, 3).is_none());
        assert!(Miniature::new((1 << 30) + 1, 0).is_none());
        assert!(Miniature::new(1 << 40, 64).is_none());
        assert!(Miniature::new(8, 3).is_some());
        assert!(Miniature::new(u64::MAX, 34).is_some());
    }

    /// An object above the scaled size misses at each lookup and evicts nothing, and an object of no unit charges one: in two units, two objects of no unit stay resident beside a refused object of three, and a third object of no unit evicts the older of them alone.
    #[test]
    fn an_object_above_the_scaled_size_is_missed_and_not_kept() {
        let mut miniature = Miniature::new(2, 0).expect("two entries");
        for (fingerprint, units) in [(1, 0), (2, 0), (3, 3), (3, 3), (1, 0), (2, 0)] {
            miniature.record(fingerprint, units);
        }
        assert_eq!(miniature.misses(), 4);
        // Both bits are set, so the hand clears them and evicts the tail, key 1; key 2 stays and takes its bit again.
        miniature.record(4, 0);
        miniature.record(2, 0);
        assert_eq!(miniature.misses(), 5);
        miniature.record(1, 0);
        assert_eq!(miniature.misses(), 6);
    }

    /// The estimate never passes the lookups recorded: one sampled miss at a shift of four stands for sixteen lookups where one was recorded, and the miniature answers one.
    #[test]
    fn the_misses_are_held_to_the_lookups_recorded() {
        let mut miniature = Miniature::new(1 << 10, 4).expect("64 entries");
        // The mix of fingerprint zero is zero, under every limit.
        miniature.record(0, 1);
        assert_eq!((miniature.misses(), miniature.references()), (1, 1));
    }
}
