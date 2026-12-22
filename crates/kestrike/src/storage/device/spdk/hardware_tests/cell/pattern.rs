//! `class`, `fate` and `content` derive each key's class, fate and bytes from the seed and key. `steps` schedules every fill at `base` before processing fates, and `acts` collects that schedule. `steps` invalidates `Twice` and `Invalidated` keys at `base` and refills `Twice` keys at `base + 1`. Because `fate` draws separately for each key, a small pattern may represent only a subset of fates.

#[cfg(test)]
use super::ops::content;
use super::ops::{Class, Op};
use crate::storage::seeded::SplitMix64;

pub(crate) const DEFAULT_KEYS: u64 = 2048;
const MAX_KEYS: u64 = 1 << 24;
const CLASS_DRAW: u64 = 0x636c_6173_7300_0001;
const FATE_DRAW: u64 = 0x6661_7465_0000_0002;

/// `Once` keeps the key's first fill. For `Twice`, `steps` invalidates that fill and refills the key at the next version. For `Invalidated`, `steps` invalidates the first fill.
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

/// The pattern of one exercise; its versions run from `base` to `base + 1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pattern {
    pub(crate) seed: u64,
    pub(crate) keys: u64,
    base: u64,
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
        let sized = |class: &Class| {
            (class.metadata.checked_add(class.body))
                .is_some_and(|length| (1..=super::inputs::MAX_RECORD).contains(&(length as u64)))
        };
        if !classes.iter().all(sized) {
            return Err(
                "a class's metadata and body lengths sum to 0, overflow or pass 1 GiB".to_owned(),
            );
        }
        let total = (weights.iter())
            .try_fold(0u64, |sum, &weight| sum.checked_add(weight))
            .filter(|&total| total > 0)
            .ok_or("the weights sum to 0 or past u64")?;
        Ok(Self {
            seed,
            keys,
            base: 1,
            classes,
            weights: weights.to_vec(),
            total,
        })
    }

    /// `starting_at` requires `1 <= base < u64::MAX`. Every key gets its first fill at `base`; only `Twice` keys get a second fill at `base + 1`. If `base` exceeds every version in another ledger, every fill uses a version above that ledger's range.
    pub(crate) fn starting_at(self, base: u64) -> Result<Self, String> {
        if base == 0 || base == u64::MAX {
            return Err("the pattern's base version is 0 or leaves no second version".to_owned());
        }
        Ok(Self { base, ..self })
    }

    fn draw(&self, key: u64, which: u64) -> u64 {
        let stream = SplitMix64::new(self.seed ^ which).next_u64();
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

    #[unit_fixture]
    #[cfg(test)]
    pub(crate) fn issued(&self, key: u64) -> u64 {
        match self.fate(key) {
            Fate::Twice => self.base + 1,
            Fate::Once | Fate::Invalidated => self.base,
        }
    }

    pub(crate) fn length(&self, key: u64) -> usize {
        let class = self.classes[self.class(key)];
        class.metadata + class.body
    }

    pub(crate) fn intact(&self, key: u64, version: u64, bytes: &[u8]) -> bool {
        bytes.len() == self.length(key)
            && super::ops::Pattern::new(self.seed, key, version).matches(bytes)
    }

    #[cfg(test)]
    pub(crate) fn content(&self, key: u64, version: u64) -> Vec<u8> {
        content(self.seed, key, version, self.length(key))
    }

    /// `steps` yields all base-version fills before any invalidation or second fill. Both passes visit keys in ascending order. The second pass computes each key's acts together when it reaches that key.
    pub(crate) fn steps(&self) -> impl Iterator<Item = Act> + '_ {
        let (first, second) = (self.base, self.base + 1);
        let act = |op, key, version| Act { op, key, version };
        let fills = (0..self.keys).map(move |key| act(Op::Fill, key, first));
        let fates = (0..self.keys).flat_map(move |key| {
            let gone = Some(act(Op::Invalidate, key, first));
            let later = match self.fate(key) {
                Fate::Once => [None, None],
                Fate::Twice => [gone, Some(act(Op::Fill, key, second))],
                Fate::Invalidated => [gone, None],
            };
            later.into_iter().flatten()
        });
        fills.chain(fates)
    }

    pub(crate) fn acts(&self) -> Vec<Act> {
        self.steps().collect()
    }
}
