//! Invariants:
//!
//! - Exactly one [`Checker`] accepts the job when `push` succeeds.
//! - `push` starts with the checker that owes the fewest body bytes, breaking ties by lowest index. It passes over each checker with no room in cyclic index order, and gives the job to the first that has room.
//! - After a checker returns a verdict, `take` starts its next scan at the following checker, wrapping to the first.

use crate::net::auth::KeyRing;
use crate::storage::NicHold;

use super::checker::Checker;
use super::job::{Held, Job, Refused, Verdict};
use super::runtime::{Runtime, Std};
use super::worker::{Empty, Source};

pub struct Checkers<H, P, R: Runtime = Std> {
    set: Vec<Checker<H, P, R>>,
    hits: Box<[u64]>,
    next: usize,
}

pub type BodyCheckers<'a, P> = Checkers<NicHold<'a>, P, Std>;

impl<H: Held, P: Copy + Send + 'static> Checkers<H, P, Std> {
    pub fn start(capacity: u32, cpus: &[usize], ring: &KeyRing) -> std::io::Result<Self> {
        Self::start_with(capacity, cpus, ring, vec![Empty; cpus.len()])
    }

    pub(crate) fn start_with<S: Source + Send + 'static>(
        capacity: u32,
        cpus: &[usize],
        ring: &KeyRing,
        sources: Vec<S>,
    ) -> std::io::Result<Self> {
        assert_eq!(sources.len(), cpus.len(), "each CPU's thread has a source");
        if cpus.is_empty() {
            return Ok(Self::over(vec![Checker::start(capacity, None, ring)?]));
        }
        let start = |(cpu, source): (&usize, S)| Checker::start_with(capacity, *cpu, ring, source);
        let set: std::io::Result<Vec<_>> = cpus.iter().zip(sources).map(start).collect();
        Ok(Self::over(set?))
    }
}

impl<H: Held, P: Copy, R: Runtime> Checkers<H, P, R> {
    pub(super) fn over(set: Vec<Checker<H, P, R>>) -> Self {
        Self {
            hits: vec![0; set.len()].into_boxed_slice(),
            set,
            next: 0,
        }
    }

    pub fn rekey(&mut self, ring: &KeyRing) {
        self.set.iter_mut().for_each(|checker| checker.rekey(ring));
    }

    pub fn threads(&self) -> usize {
        self.set
            .iter()
            .filter(|checker| checker.on_thread())
            .count()
    }

    pub fn out(&self) -> u32 {
        self.set.iter().map(Checker::out).sum()
    }

    /// The return value counts verdicts returned by [`take`](Self::take) across all checkers, modulo 2^32.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn taken(&self) -> u32 {
        (self.set.iter()).fold(0, |sum, checker| sum.wrapping_add(checker.taken))
    }

    /// The holds of the jobs out, by checker and slot.
    #[cfg(test)]
    pub(crate) fn held(&self) -> impl Iterator<Item = &H> {
        self.set
            .iter()
            .flat_map(|checker| checker.out.iter().flatten())
    }

    pub fn owes(&self) -> impl Iterator<Item = u64> + '_ {
        self.set.iter().map(Checker::owed)
    }

    pub fn hits_owe(&mut self, owed: impl Iterator<Item = u64>) {
        for (hits, owed) in self.hits.iter_mut().zip(owed) {
            *hits = owed;
        }
    }

    pub fn owed(&self) -> u64 {
        self.set.iter().map(Checker::owed).sum()
    }

    #[cfg(test)]
    pub(crate) fn answered(&self) -> bool {
        self.set.iter().all(Checker::answered)
    }

    pub fn failed(&self) -> bool {
        self.set.iter().any(Checker::failed)
    }

    #[inline]
    pub fn push(&mut self, hold: H, job: Job<P>) -> Result<(), Refused<H, P>> {
        let count = self.set.len();
        let least = (0..count).min_by_key(|&at| self.set[at].owed() + self.hits[at]);
        let from = least.unwrap_or(0);
        let mut order = (from..count).chain(0..from);
        match order.find(|&at| self.set[at].room()) {
            Some(at) => self.set[at].push(hold, job),
            None => Err(Refused { hold, job }),
        }
    }

    pub fn publish(&mut self) {
        self.set.iter_mut().for_each(Checker::publish);
    }

    pub fn check_here(&self, refused: &Refused<H, P>) -> Option<Verdict<P>> {
        self.set.first()?.check_here(refused)
    }

    pub fn take(&mut self) -> Option<Verdict<P>> {
        let count = self.set.len();
        for step in 0..count {
            let at = (self.next + step) % count;
            if let Some(verdict) = self.set[at].take() {
                self.next = (at + 1) % count;
                return Some(verdict);
            }
        }
        None
    }

    pub fn end(self) -> Vec<Verdict<P>> {
        self.set.into_iter().flat_map(Checker::end).collect()
    }
}
