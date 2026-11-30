use super::ops::{Class, Op, content};
use crate::storage::seeded::SplitMix64;

pub(crate) const DEFAULT_KEYS: u64 = 2048;
const MAX_KEYS: u64 = 1 << 24;
const CLASS_DRAW: u64 = 0x636c_6173_7300_0001;
const FATE_DRAW: u64 = 0x6661_7465_0000_0002;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fate {
    Once,
    Twice,
    Invalidated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Act {
    pub(crate) op: Op,
    pub(crate) key: u64,
    pub(crate) version: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pattern {
    pub(crate) seed: u64,
    pub(crate) keys: u64,
    classes: Vec<Class>,
    weights: Vec<u64>,
    total: u64,
}

impl Pattern {
    pub(crate) fn new(
        seed: u64,
        keys: u64,
        classes: Vec<Class>,
        weights: &[u64],
    ) -> Result<Self, String> {
        if !(1..=MAX_KEYS).contains(&keys) {
            return Err("the key count is outside 1 to 16777216".to_owned());
        }
        if classes.is_empty() || classes.len() != weights.len() {
            return Err("the workload's classes and weights differ in count".to_owned());
        }
        let total = (weights.iter())
            .try_fold(0u64, |sum, &weight| sum.checked_add(weight))
            .filter(|&total| total > 0)
            .ok_or("the weights sum to 0 or past u64")?;
        Ok(Self {
            seed,
            keys,
            classes,
            weights: weights.to_vec(),
            total,
        })
    }

    fn draw(&self, key: u64, salt: u64) -> u64 {
        let stream = SplitMix64::new(self.seed ^ salt).next_u64();
        SplitMix64::new(stream ^ key).next_u64()
    }

    pub(crate) fn class(&self, key: u64) -> usize {
        let mut at = self.draw(key, CLASS_DRAW) % self.total;
        for (class, &weight) in self.weights.iter().enumerate() {
            if at < weight {
                return class;
            }
            at -= weight;
        }
        self.weights.len() - 1
    }

    pub(crate) fn classes(&self) -> &[Class] {
        &self.classes
    }

    pub(crate) fn fate(&self, key: u64) -> Fate {
        match self.draw(key, FATE_DRAW) % 3 {
            0 => Fate::Once,
            1 => Fate::Twice,
            _ => Fate::Invalidated,
        }
    }

    pub(crate) fn issued(&self, key: u64) -> u64 {
        if self.fate(key) == Fate::Twice { 2 } else { 1 }
    }

    pub(crate) fn content(&self, key: u64, version: u64) -> Vec<u8> {
        let class = self.classes[self.class(key)];
        content(self.seed, key, version, class.metadata + class.body)
    }

    pub(crate) fn acts(&self) -> Vec<Act> {
        let act = |op, key, version| Act { op, key, version };
        let mut acts: Vec<Act> = (0..self.keys).map(|key| act(Op::Fill, key, 1)).collect();
        for key in 0..self.keys {
            match self.fate(key) {
                Fate::Once => {}
                Fate::Twice => {
                    acts.push(act(Op::Invalidate, key, 1));
                    acts.push(act(Op::Fill, key, 2));
                }
                Fate::Invalidated => acts.push(act(Op::Invalidate, key, 1)),
            }
        }
        acts
    }
}
