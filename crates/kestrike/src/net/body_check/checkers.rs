//! Invariants:
//!
//! - Exactly one [`Checker`] accepts the job when `push` succeeds.
//! - `push` starts with the checker that owes the fewest body bytes, breaking ties by lowest index. After each refusal, `push` advances in cyclic index order until a checker accepts or all refuse.
//! - After a checker returns a verdict, `take` starts its next scan at the following checker, wrapping to the first.

use crate::net::auth::KeyRing;
use crate::storage::NicHold;

use super::checker::Checker;
use super::job::{Held, Job, Refused, Verdict};
use super::runtime::{Runtime, Std};
use super::worker::Source;

pub struct Checkers<H, P, R: Runtime = Std> {
    set: Vec<Checker<H, P, R>>,
    next: usize,
}

pub type BodyCheckers<'a, P> = Checkers<NicHold<'a>, P, Std>;

impl<H: Held, P: Copy + Send + 'static> Checkers<H, P, Std> {
    pub fn start(capacity: u32, cpus: &[usize], ring: &KeyRing) -> std::io::Result<Self> {
        let set = match cpus {
            [] => vec![Checker::start(capacity, None, ring)?],
            cpus => (cpus.iter())
                .map(|cpu| Checker::start(capacity, Some(*cpu), ring))
                .collect::<std::io::Result<_>>()?,
        };
        Ok(Self::over(set))
    }

    /// Only the checker for `cpus[0]` receives `source`. If `cpus` is empty, `start_with` delegates to [`start`](Self::start) and drops `source`.
    pub(crate) fn start_with(
        capacity: u32,
        cpus: &[usize],
        ring: &KeyRing,
        source: impl Source + Send + 'static,
    ) -> std::io::Result<Self> {
        if cpus.is_empty() {
            return Self::start(capacity, cpus, ring);
        }
        let mut source = Some(source);
        let set = (cpus.iter())
            .map(|cpu| match source.take() {
                Some(source) => Checker::start_with(capacity, *cpu, ring, source),
                None => Checker::start(capacity, Some(*cpu), ring),
            })
            .collect::<std::io::Result<_>>()?;
        Ok(Self::over(set))
    }
}

impl<H: Held, P: Copy, R: Runtime> Checkers<H, P, R> {
    pub(super) fn over(set: Vec<Checker<H, P, R>>) -> Self {
        Self { set, next: 0 }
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

    #[cfg(test)]
    pub(super) fn owes(&self) -> Vec<u64> {
        self.set.iter().map(Checker::owed).collect()
    }

    pub fn owed(&self) -> u64 {
        self.set.iter().map(Checker::owed).sum()
    }

    pub fn failed(&self) -> bool {
        self.set.iter().any(Checker::failed)
    }

    #[expect(
        clippy::result_large_err,
        reason = "a refused push hands its hold and its job back by value, with no allocation"
    )]
    pub fn push(&mut self, hold: H, job: Job<P>) -> Result<(), Refused<H, P>> {
        let count = self.set.len();
        let least = (0..count).min_by_key(|&at| self.set[at].owed());
        let mut offered = Refused { hold, job };
        for step in 0..count {
            let at = (least.unwrap_or(0) + step) % count;
            match self.set[at].push(offered.hold, offered.job) {
                Ok(()) => return Ok(()),
                Err(back) => offered = back,
            }
        }
        Err(offered)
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
