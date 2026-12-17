//! One miniature SIEVE cache per pool size processes the same hash-sampled request stream.
//!
//! Each cache has capacity `max(1, round(size * rate))` units and processes every request whose key hash is at or below `threshold`. Its sampled hit fraction estimates the SIEVE hit fraction at the original pool size (Waldspurger et al., USENIX ATC 2017). SIEVE tracks reuse with a visited flag while preserving insertion order (Zhang et al., NSDI 2024).

use std::collections::HashMap;

use super::outside_reuse::{mix, threshold};

const NONE: u32 = u32::MAX;

struct Member {
    key: u64,
    units: u64,
    newer: u32,
    older: u32,
    visited: bool,
}

struct Sieve {
    room: u64,
    used: u64,
    members: Vec<Member>,
    free: Vec<u32>,
    places: HashMap<u64, u32>,
    newest: u32,
    oldest: u32,
    hand: u32,
    hits: u64,
}

impl Sieve {
    fn new(room: u64) -> Self {
        Self {
            room,
            used: 0,
            members: Vec::new(),
            free: Vec::new(),
            places: HashMap::new(),
            newest: NONE,
            oldest: NONE,
            hand: NONE,
            hits: 0,
        }
    }

    fn evict(&mut self) {
        let mut at = match self.hand {
            NONE => self.oldest,
            hand => hand,
        };
        while self.members[at as usize].visited {
            self.members[at as usize].visited = false;
            at = match self.members[at as usize].newer {
                NONE => self.oldest,
                newer => newer,
            };
        }
        let Member {
            key,
            units,
            newer,
            older,
            ..
        } = self.members[at as usize];
        match newer {
            NONE => self.newest = older,
            newer => self.members[newer as usize].older = older,
        }
        match older {
            NONE => self.oldest = newer,
            older => self.members[older as usize].newer = newer,
        }
        self.hand = newer;
        self.used -= units;
        self.places.remove(&key);
        self.free.push(at);
    }

    fn request(&mut self, key: u64, units: u64, counting: bool) {
        if let Some(&at) = self.places.get(&key) {
            self.members[at as usize].visited = true;
            self.hits += u64::from(counting);
            return;
        }
        if units > self.room {
            return;
        }
        while self.used + units > self.room {
            self.evict();
        }
        let member = Member {
            key,
            units,
            newer: NONE,
            older: self.newest,
            visited: false,
        };
        let at = match self.free.pop() {
            Some(at) => {
                self.members[at as usize] = member;
                at
            }
            None => {
                self.members.push(member);
                (self.members.len() - 1) as u32
            }
        };
        match self.newest {
            NONE => self.oldest = at,
            newest => self.members[newest as usize].newer = at,
        }
        self.newest = at;
        self.used += units;
        self.places.insert(key, at);
    }
}

pub(crate) struct Small {
    threshold: u64,
    salt: u64,
    rate: f64,
    caches: Vec<(u64, Sieve)>,
    requests: (u64, u64),
    counting: bool,
}

impl Small {
    pub(crate) fn new(rate: f64, salt: u64, sizes: &[u64]) -> Self {
        assert!(rate > 0.0 && rate <= 1.0, "rate {rate}");
        let room = |size: u64| ((size as f64 * rate).round() as u64).max(1);
        Self {
            threshold: threshold(rate),
            salt: mix(salt),
            rate,
            caches: (sizes.iter())
                .map(|&size| (size, Sieve::new(room(size))))
                .collect(),
            requests: (0, 0),
            counting: false,
        }
    }

    pub(crate) fn count(&mut self) {
        self.counting = true;
    }

    pub(crate) fn record(&mut self, key: u64, units: u64) {
        self.requests.0 += u64::from(self.counting);
        if mix(key ^ self.salt) > self.threshold {
            return;
        }
        self.requests.1 += u64::from(self.counting);
        for (_, cache) in &mut self.caches {
            cache.request(key, units, self.counting);
        }
    }

    pub(crate) fn read(&self) -> Vec<(u64, f64, f64)> {
        let (offered, sampled) = self.requests;
        let expected = offered as f64 * self.rate;
        (self.caches.iter())
            .map(|(size, cache)| {
                let raw = cache.hits as f64 / sampled.max(1) as f64;
                let adjusted = (cache.hits as f64 + expected - sampled as f64) / expected.max(1.0);
                (*size, raw, adjusted.clamp(0.0, 1.0))
            })
            .collect()
    }
}
