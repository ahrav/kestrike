//! Invariants:
//!
//! - Exactly one [`Checker`] accepts the job when `push` succeeds.
//! - `push` starts with the checker that owes the fewest body bytes, breaking ties by the first in cyclic index order from `first`. It passes over each checker with no room in cyclic index order, and gives the job to the first that has room.
//! - `first` is 0 for a set on threads of its own, so its ties go to the lowest index. A set that `start_on` made takes the count of the sets that took its threads before it, modulo the count of the threads, so the sets of one [`Threads`] start their ties on its threads in turn.
//! - After a checker returns a verdict, `take` starts its next scan at the following checker, wrapping to the first.
//! - A set that `start_on` made holds the checkers of its own owner alone: the other sets on the same threads are not read, so `push` orders its checkers by what this set owes them.

use crate::net::auth::KeyRing;
use crate::storage::NicHold;

use super::checker::Checker;
use super::job::{Held, Job, Refused, Verdict};
use super::runtime::{Runtime, Std};
use super::threads::Threads;
use super::worker::{Empty, Source};

pub struct Checkers<H, P, R: Runtime = Std> {
    set: Vec<Checker<H, P, R>>,
    hits: Box<[u64]>,
    next: usize,
    first: usize,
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

impl<H: Held, P: Copy + Send + 'static> Checkers<H, P, Std> {
    /// One checker for each thread of `threads`, its worker on that thread beside those of the sets that took the threads before, or one inline checker where `threads` holds no thread. `threads` outlives the set's last job out.
    pub fn start_on(capacity: u32, threads: &Threads, ring: &KeyRing) -> std::io::Result<Self> {
        Self::start_on_with(capacity, threads, ring, vec![Empty; threads.len()])
    }

    /// [`start_on`](Self::start_on) with a source for the worker on each thread, as `start_with` gives each thread of a set's own.
    pub(crate) fn start_on_with<S: Source + Send + 'static>(
        capacity: u32,
        threads: &Threads,
        ring: &KeyRing,
        sources: Vec<S>,
    ) -> std::io::Result<Self> {
        assert_eq!(
            sources.len(),
            threads.len(),
            "each thread's worker has a source"
        );
        if threads.is_empty() {
            return Ok(Self::over(vec![Checker::start(capacity, None, ring)?]));
        }
        let start = |(at, source)| Checker::start_on(capacity, threads, at, ring, source);
        let set: std::io::Result<Vec<_>> = sources.into_iter().enumerate().map(start).collect();
        let mut set = Self::over(set?);
        set.first = threads.place() % threads.len();
        Ok(set)
    }
}

impl<H: Held, P: Copy, R: Runtime> Checkers<H, P, R> {
    pub(super) fn over(set: Vec<Checker<H, P, R>>) -> Self {
        Self {
            hits: vec![0; set.len()].into_boxed_slice(),
            set,
            next: 0,
            first: 0,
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

    pub fn failed(&self) -> bool {
        self.set.iter().any(Checker::failed)
    }

    #[inline]
    pub fn push(&mut self, hold: H, job: Job<P>) -> Result<(), Refused<H, P>> {
        let count = self.set.len();
        let ties = (self.first..count).chain(0..self.first);
        let least = ties.min_by_key(|&at| self.set[at].owed() + self.hits[at]);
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
