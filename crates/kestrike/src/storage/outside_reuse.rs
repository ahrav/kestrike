//! The sketch estimates hit shares for several pool sizes under a recency order in one pass over a request stream.
//!
//! The sketch samples every request for a key whose hash is at or below `threshold`. On a sampled request for a held key, the sketch sums the key's units and those of all more recently requested held keys. Dividing that sum by `rate` estimates the smallest recency-ordered pool that would retain the key (Waldspurger et al., *Efficient MRC construction with SHARDS*, FAST 2015). At `rate == 1`, the sum gives the exact capacity required (Mattson et al., *Evaluation techniques for storage hierarchies*, 1970).
//!
//! Invariants:
//!
//! - ONE-PLACE: each held key has one place in the tree, the place of its last request, which holds its units; `held` is the tree's total.
//! - BOUNDED: `held` stays at or below `limit`, which rounds `largest * rate` up to whole units with a minimum of one unit. The sketch evicts the least recently requested key first and treats its next request as a miss at every configured size.

use std::collections::{HashMap, VecDeque};

/// The length of [`Read::left`]: keys by their requests, 1, 2, 3 to 4, 5 to 8, and on by doubling to 65 or more.
pub(crate) const BUCKETS: usize = 8;

struct Held {
    place: usize,
    units: u64,
    requests: u64,
}

/// [`Sketch::count`] starts the interval of `requests`, `shares` and `left`; `most` spans the sketch's lifetime.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Read {
    pub rate: f64,
    /// The requests offered and the requests of sampled keys among them.
    pub requests: (u64, u64),
    /// The most keys held at once.
    pub most: usize,
    /// Each entry gives the pool size in units, the fraction of sampled requests whose reach fits that size, and the hit fraction adjusted to the expected sample count (`requests.0 * rate`).
    pub shares: Vec<(u64, f64, f64)>,
    /// The keys that left the stack, by the requests each got while held.
    pub left: [u64; BUCKETS],
}

pub(crate) struct Sketch {
    threshold: u64,
    salt: u64,
    rate: f64,
    limit: u64,
    sizes: Vec<u64>,
    fits: Vec<u64>,
    requests: (u64, u64),
    counting: bool,
    keys: HashMap<u64, Held>,
    order: VecDeque<(usize, u64)>,
    tree: Vec<u64>,
    next: usize,
    held: u64,
    most: usize,
    left: [u64; BUCKETS],
}

/// `mix` returns the first SplitMix64 output from initial state `key`.
pub(super) fn mix(key: u64) -> u64 {
    let mut z = key.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

pub(super) fn threshold(rate: f64) -> u64 {
    match rate < 1.0 {
        true => (rate * 2f64.powi(64)) as u64,
        false => u64::MAX,
    }
}

fn bucket(requests: u64) -> usize {
    let above = requests.saturating_sub(1).checked_ilog2();
    above.map_or(0, |bits| bits as usize + 1).min(BUCKETS - 1)
}

impl Sketch {
    /// `new` requires `rate` in `(0, 1]` and a nonempty, strictly increasing `sizes` slice.
    pub(crate) fn new(rate: f64, salt: u64, sizes: &[u64]) -> Self {
        assert!(rate > 0.0 && rate <= 1.0, "rate {rate}");
        assert!(sizes.windows(2).all(|pair| pair[0] < pair[1]), "{sizes:?}");
        let largest = *sizes.last().expect("a size");
        Self {
            threshold: threshold(rate),
            salt: mix(salt),
            rate,
            limit: ((largest as f64 * rate).ceil() as u64).max(1),
            sizes: sizes.to_vec(),
            fits: vec![0; sizes.len()],
            requests: (0, 0),
            counting: false,
            keys: HashMap::new(),
            order: VecDeque::new(),
            tree: vec![0; 1 << 10],
            next: 1,
            held: 0,
            most: 0,
            left: [0; BUCKETS],
        }
    }

    pub(crate) fn count(&mut self) {
        self.counting = true;
    }

    fn add(&mut self, mut place: usize, units: u64) {
        while place < self.tree.len() {
            self.tree[place] += units;
            place += place.isolate_lowest_one();
        }
    }

    fn take(&mut self, mut place: usize, units: u64) {
        while place < self.tree.len() {
            self.tree[place] -= units;
            place += place.isolate_lowest_one();
        }
    }

    fn through(&self, mut place: usize) -> u64 {
        let mut sum = 0;
        while place > 0 {
            sum += self.tree[place];
            place -= place.isolate_lowest_one();
        }
        sum
    }

    fn shed(&mut self) {
        while let Some((place, key)) = self.order.pop_front() {
            if self.keys.get(&key).is_none_or(|held| held.place != place) {
                continue;
            }
            let Some(held) = self.keys.remove(&key) else {
                continue;
            };
            self.take(place, held.units);
            self.held -= held.units;
            self.left[bucket(held.requests)] += u64::from(self.counting);
            return;
        }
    }

    fn repack(&mut self) {
        let keys = &self.keys;
        let live: Vec<u64> = (self.order.drain(..))
            .filter(|(place, key)| keys.get(key).is_some_and(|held| held.place == *place))
            .map(|(_, key)| key)
            .collect();
        self.tree.clear();
        self.tree.resize((live.len() * 2).max(1 << 10) + 1, 0);
        for (at, key) in live.into_iter().enumerate() {
            let place = at + 1;
            let held = self.keys.get_mut(&key).expect("a live key");
            held.place = place;
            let units = held.units;
            self.add(place, units);
            self.order.push_back((place, key));
        }
        self.next = self.order.len() + 1;
    }

    pub(crate) fn record(&mut self, key: u64, units: u64) {
        self.requests.0 += u64::from(self.counting);
        if mix(key ^ self.salt) > self.threshold {
            return;
        }
        self.requests.1 += u64::from(self.counting);
        if self.next == self.tree.len() {
            self.repack();
        }
        let place = self.next;
        self.next += 1;
        let earlier = self
            .keys
            .get(&key)
            .map(|held| (held.place, held.units, held.requests));
        let mut requests = 1;
        if let Some((was, had, asked)) = earlier {
            requests = asked + 1;
            let reach = (self.held - self.through(was)) as f64 / self.rate + units as f64;
            let at = self.sizes.partition_point(|&size| (size as f64) < reach);
            if let Some(fit) = self.fits.get_mut(at).filter(|_| self.counting) {
                *fit += 1;
            }
            self.take(was, had);
            self.held -= had;
        }
        let held = Held {
            place,
            units,
            requests,
        };
        self.keys.insert(key, held);
        self.add(place, units);
        self.held += units;
        self.order.push_back((place, key));
        while self.held > self.limit {
            self.shed();
        }
        self.most = self.most.max(self.keys.len());
    }

    pub(crate) fn read(&self) -> Read {
        let (offered, sampled) = self.requests;
        let expected = offered as f64 * self.rate;
        let mut within = 0;
        let shares = (self.sizes.iter().zip(&self.fits))
            .map(|(&size, &fit)| {
                within += fit;
                let raw = within as f64 / sampled.max(1) as f64;
                let adjusted = (within as f64 + expected - sampled as f64) / expected.max(1.0);
                (size, raw, adjusted.clamp(0.0, 1.0))
            })
            .collect();
        Read {
            rate: self.rate,
            requests: self.requests,
            most: self.most,
            shares,
            left: self.left,
        }
    }
}
