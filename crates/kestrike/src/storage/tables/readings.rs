//! The order by reading of a warm load's members.
//!
//! Each row that a load installs, a checkpoint's and a suffix's alike, holds the portable pair of its publication, and
//! the pair gives the clock reading that the publication took. [`ByReading`] turns the readings into ranks: a sample of
//! them, at most [`SAMPLED`], parts the members into parts of about one size. A lane gives each member the insertion
//! step of its part and keeps one list a part, and the fold strings the lists together from the oldest part, at the
//! tail, to the newest ([`Tables::fold_lanes`](super::Tables::fold_lanes)).
//!
//! The members of one part share a step and follow each other in the order of their installs, or, behind
//! [`Tables::order_parts`](super::Tables::order_parts), in the order of their places.
//!
//! Invariants owned by this module:
//!
//! - WITHIN-THE-LOAD: each step given is one that the load reserved, so a capture, which starts behind the load, cuts
//!   the same members whatever their order.
//! - UNWRITTEN: the order stands in the tables alone. The rows keep their pairs, so a further load of the same rows
//!   samples the same readings.

use super::super::policy::POLICY_NONE;
use super::Part;

/// The most readings in the sample.
const SAMPLED: usize = 1023;

/// The parts of the largest sample.
pub(crate) const PARTS: usize = SAMPLED + 1;

#[derive(Debug)]
pub(crate) struct ByReading {
    /// The sampled readings, ascending: part `k` holds the readings above the `k - 1`th up to the `k`th.
    bounds: [u64; SAMPLED],
    sampled: u32,
    /// The insertion clock ahead of the load's first install, and the members that the load installs.
    before: u64,
    members: u64,
    /// The newest member linked in each part, or [`POLICY_NONE`].
    newest: [u32; PARTS],
    /// The parts, from the oldest on, that [`Tables::order_parts`](super::Tables::order_parts) ordered.
    placed: u32,
}

impl ByReading {
    pub(crate) const fn none() -> Self {
        Self {
            bounds: [0; SAMPLED],
            sampled: 0,
            before: 0,
            members: 0,
            newest: [POLICY_NONE; PARTS],
            placed: 0,
        }
    }

    /// Samples `readings`, one for each of the `members` that a load is about to install with the insertion clock at
    /// `before`.
    pub(crate) fn sample(
        &mut self,
        readings: impl Iterator<Item = u64>,
        members: usize,
        before: u64,
    ) {
        *self = Self::none();
        (self.before, self.members) = (before, members as u64);
        let apart = members.div_ceil(SAMPLED).max(1);
        for (bound, reading) in self.bounds.iter_mut().zip(readings.step_by(apart)) {
            *bound = reading;
            self.sampled += 1;
        }
        self.bounds[..self.sampled as usize].sort_unstable();
    }

    pub(super) fn parts(&self) -> usize {
        self.sampled as usize + 1
    }

    /// The part of `reading`, the oldest at zero.
    #[inline(always)]
    pub(super) fn part(&self, reading: u64) -> usize {
        self.bounds[..self.sampled as usize].partition_point(|&bound| bound < reading)
    }

    /// The insertion step of the members of `part`, in `before + 1..=before + members`.
    #[inline(always)]
    pub(super) fn step(&self, part: usize) -> u64 {
        let end = (part as u64 + 1) * self.members;
        self.before + end.div_ceil(self.parts() as u64)
    }

    /// The member that a list of `part` goes ahead of, where `newest` becomes the newest of the part: the newest of the
    /// part so far, or else of the nearest older part that holds a member. [`POLICY_NONE`] where none does.
    pub(super) fn behind(&mut self, part: usize, newest: u32) -> u32 {
        let older = newest_of(&self.newest[..=part]);
        self.newest[part] = newest;
        older
    }

    /// The parts that a step of the order by place takes: those that hold a member among the next `run / mean` parts,
    /// where `mean` is the members a part, rounded up to a multiple of `beside`. None once every part is taken.
    pub(super) fn next_parts(&mut self, run: usize, beside: usize) -> Vec<Part> {
        let parts = self.parts();
        let span = (run as u64 * parts as u64 / self.members.max(1)) as usize;
        let span = span.max(1).next_multiple_of(beside);
        let mut taken = Vec::new();
        while taken.is_empty() && (self.placed as usize) < parts {
            let from = self.placed as usize;
            let end = parts.min(from + span);
            for number in from..end {
                if self.newest[number] != POLICY_NONE {
                    taken.push(Part {
                        number,
                        newest: self.newest[number],
                        older: newest_of(&self.newest[..number]),
                    });
                }
            }
            self.placed = end as u32;
        }
        taken
    }

    /// Whether every part that holds a member was taken.
    pub(super) fn placed(&self) -> bool {
        newest_of(&self.newest[self.placed as usize..]) == POLICY_NONE
    }

    /// `newest` leads `part` from here on.
    pub(super) fn leads(&mut self, part: usize, newest: u32) {
        self.newest[part] = newest;
    }
}

/// The newest member of `parts`, whose last part is the newest.
fn newest_of(parts: &[u32]) -> u32 {
    let newest = parts.iter().rev().find(|&&member| member != POLICY_NONE);
    newest.copied().unwrap_or(POLICY_NONE)
}

#[cfg(test)]
#[path = "readings_tests.rs"]
mod tests;
