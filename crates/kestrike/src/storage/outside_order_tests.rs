//! Seeded histories under each order of `outside_order`: the engine's victim at every eviction and its list after every step equal an oracle's, and the domain's structure is checked after every step.

use std::collections::{BTreeMap, BTreeSet};

use super::evict_tests::{domain, drain, evict, hit, publish, ready, victim};
use super::outside_order;
use super::seeded::SplitMix64;

const SLOTS: usize = 24;

/// One order's members oldest first, in a main part and a probation part, and the visited ones. Orders `1` and `2` keep every member in the main part.
struct Oracle {
    order: u8,
    share: usize,
    main: Vec<usize>,
    small: Vec<usize>,
    visited: BTreeSet<usize>,
}

impl Oracle {
    fn insert(&mut self, slot: usize) {
        match self.order {
            3 => self.small.push(slot),
            _ => self.main.push(slot),
        }
    }

    fn evict(&mut self) -> Option<usize> {
        loop {
            let members = self.main.len() + self.small.len();
            if members == 0 {
                return None;
            }
            let probation = !self.small.is_empty()
                && (self.small.len() * 100 >= self.share * members || self.main.is_empty());
            if probation {
                let slot = self.small.remove(0);
                if !self.visited.remove(&slot) {
                    return Some(slot);
                }
                self.main.push(slot);
            } else {
                let slot = self.main.remove(0);
                if self.order == 2 || !self.visited.remove(&slot) {
                    self.visited.remove(&slot);
                    return Some(slot);
                }
                self.main.push(slot);
            }
        }
    }

    /// The members newest first, as the engine's list reads from its head.
    fn list(&self) -> Vec<usize> {
        let older = self.main.iter().rev();
        self.small.iter().rev().chain(older).copied().collect()
    }
}

/// Runs 600 seeded steps of fills, hits and evictions under `order` and returns the victims.
fn history(order: u8, share: u64, seed: u64) -> Vec<usize> {
    outside_order::set(order, share);
    let storage = ready(SLOTS);
    let mut oracle = Oracle {
        order,
        share: share as usize,
        main: Vec::new(),
        small: Vec::new(),
        visited: BTreeSet::new(),
    };
    let mut draws = SplitMix64::new(seed);
    let mut slot_of: BTreeMap<u8, usize> = BTreeMap::new();
    let mut victims = Vec::new();
    let mut next = 0u8;
    for step in 0..600 {
        let draw = draws.next_u64() % 100;
        if slot_of.len() < SLOTS && (draw < 30 || slot_of.len() < SLOTS / 2) {
            next = next % 200 + 1;
            while slot_of.contains_key(&next) {
                next = next % 200 + 1;
            }
            let slot = publish(&storage, next);
            slot_of.insert(next, slot);
            oracle.insert(slot);
        } else if draw < 70 {
            let at = (draws.next_u64() % slot_of.len() as u64) as usize;
            let (&key, &slot) = slot_of.iter().nth(at).expect("a resident key");
            hit(&storage, key);
            oracle.visited.insert(slot);
        } else {
            let expected = oracle.evict();
            let chosen = victim(&evict(&storage));
            assert_eq!(chosen, expected, "order {order} seed {seed} step {step}");
            if let Some(slot) = chosen {
                slot_of.retain(|_, held| *held != slot);
                victims.push(slot);
            }
            drain(&storage);
        }
        let (members, hand, ..) = domain(&storage);
        assert_eq!(
            members,
            oracle.list(),
            "order {order} seed {seed} step {step}"
        );
        if order == 3 {
            let first = oracle.small.first().map_or(u32::MAX, |&slot| slot as u32);
            assert_eq!(hand, first, "order {order} seed {seed} step {step}");
        }
    }
    outside_order::set(0, 20);
    victims
}

#[test]
fn outside_each_order_evicts_as_its_oracle_and_keeps_the_list_whole() {
    for seed in [6, 7, 8] {
        for (order, share) in [(1, 20), (2, 20), (3, 20), (3, 50), (3, 0), (3, 101)] {
            let victims = history(order, share, seed);
            assert!(
                victims.len() > 100,
                "order {order} seed {seed}: {}",
                victims.len()
            );
        }
    }
}

/// Four objects, the oldest two hit. The clock order keeps both and evicts the third; insertion order evicts the oldest; the split order with every member on probation evicts the third and leaves the hit pair in the main part.
#[test]
fn outside_a_hit_member_outlives_an_older_unhit_one_under_the_clock_and_the_split_orders() {
    let first = |order: u8, share: u64| {
        outside_order::set(order, share);
        let storage = ready(SLOTS);
        let slots: Vec<usize> = (1..=4).map(|key| publish(&storage, key)).collect();
        hit(&storage, 1);
        hit(&storage, 2);
        let chosen = victim(&evict(&storage)).expect("a victim");
        let (members, hand, ..) = domain(&storage);
        outside_order::set(0, 20);
        (
            slots.iter().position(|&slot| slot == chosen),
            members.len(),
            hand,
        )
    };
    assert_eq!(first(1, 20).0, Some(2));
    assert_eq!(first(2, 20).0, Some(0));
    let (chosen, members, hand) = first(3, 20);
    assert_eq!((chosen, members), (Some(2), 3));
    assert_ne!(hand, u32::MAX);
}
