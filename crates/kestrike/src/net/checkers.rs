//! The owner's handle on its body checkers: one inline checker, or one or two checking threads.
//!
//! - ORDER: [`next_job`] selects the staged job and checker for the next push.

use std::collections::VecDeque;

use crate::storage::NicHold;

use super::auth::KeyRing;
use super::body_check::{BodyChecker, Job, Refused, Verdict};

pub(super) const CHECKERS: usize = 2;

#[cfg(test)]
thread_local! {
    pub(super) static HOLD_VERDICTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// [`next_job`] preserves staging order and balances assignments by outstanding body bytes.
#[inline]
pub(super) fn next_job(staged: usize, owed: &[u64]) -> Option<(usize, usize)> {
    if staged == 0 {
        return None;
    }
    let checker = (0..owed.len()).min_by_key(|at| owed[*at])?;
    Some((0, checker))
}

pub(super) struct Checkers<'a, P> {
    checkers: Vec<BodyChecker<'a, P>>,
    owed: [u64; CHECKERS],
    lens: [VecDeque<u32>; CHECKERS],
    turn: usize,
}

impl<'a, P: Copy + Send + 'static> Checkers<'a, P> {
    pub(super) fn start(capacity: u32, cpus: &[usize], ring: &KeyRing) -> std::io::Result<Self> {
        let mut checkers = Vec::with_capacity(CHECKERS);
        if cpus.is_empty() {
            checkers.push(BodyChecker::start(capacity, None, ring)?);
        }
        for cpu in cpus.iter().take(CHECKERS) {
            checkers.push(BodyChecker::start(capacity, Some(*cpu), ring)?);
        }
        let lens = std::array::from_fn(|_| VecDeque::with_capacity(capacity as usize));
        Ok(Self {
            checkers,
            owed: [0; CHECKERS],
            lens,
            turn: 0,
        })
    }

    pub(super) fn rekey(&mut self, ring: &KeyRing) {
        for checker in &mut self.checkers {
            checker.rekey(ring);
        }
    }

    pub(super) fn owed(&self) -> &[u64] {
        &self.owed[..self.checkers.len()]
    }

    pub(super) fn push(
        &mut self,
        checker: usize,
        hold: NicHold<'a>,
        job: Job<P>,
        len: u32,
    ) -> Result<(), Refused<'a, P>> {
        self.checkers[checker].push(hold, job)?;
        self.owed[checker] += u64::from(len);
        self.lens[checker].push_back(len);
        Ok(())
    }

    pub(super) fn take(&mut self) -> Option<Verdict<P>> {
        #[cfg(test)]
        if HOLD_VERDICTS.get() {
            return None;
        }
        let count = self.checkers.len();
        for step in 0..count {
            let at = (self.turn + step) % count;
            if let Some(verdict) = self.checkers[at].take() {
                let len = self.lens[at].pop_front().unwrap_or(0);
                self.owed[at] -= u64::from(len);
                self.turn = (at + 1) % count;
                return Some(verdict);
            }
        }
        None
    }

    pub(super) fn out(&self) -> u32 {
        self.checkers.iter().map(BodyChecker::out).sum()
    }

    pub(super) fn failed(&self) -> bool {
        self.checkers.iter().any(BodyChecker::failed)
    }

    pub(super) fn end(self) -> Vec<Verdict<P>> {
        let mut verdicts = Vec::new();
        for checker in self.checkers {
            verdicts.extend(checker.end());
        }
        verdicts
    }
}
