//! Restore infers eviction order from the publication instants encoded in portable expiry pairs.
//!
//! A publication stores `deadline_ns = earliest + lifetime_ms * 1_000_000`, where `earliest` is the lower bound of
//! the physical-clock reading at publication, and a restore keeps the stored pair. `deadline_ns` less the lifetime
//! is therefore a member's publication instant in every tenure that holds it.
//!
//! Invariants:
//!
//! - RELINK-KEEPS-MEMBERS: [`Tables::order_restored`] writes the policy links of the domain's members and the
//!   domain's tail, head and hand. Each member stays linked exactly once. When [`step`] finds a step,
//!   `(instant, slot)` increases from tail to head.
//! - STEP-OR-UNCHANGED: the links change when [`step`] finds a step; the hand then rests on the oldest member of
//!   the youngest dense stretch. Otherwise the queue and the hand stay as the lanes' fold left them.
//! - CONSERVATIVE-STEP: a step requires each of the two stretches behind it to span at least [`RATIO`] times the
//!   time span of the stretch ahead of it.

use super::super::policy::{POLICY_NONE, PolicySlot};
use super::super::portable::PortableExpiry;
use super::Tables;

const STRETCH_MIN: usize = 256;
const STRETCH_MAX: usize = 8192;
/// Distinct instants required in the youngest stretch.
const DISTINCT: usize = 8;
const RATIO: u128 = 3;
/// A step counts when the dense stretch above it holds at least `1 / AHEAD` of the members.
const AHEAD: usize = 32;

impl Tables<'_> {
    /// Returns the count of members behind the hand. When [`step`] finds no qualifying step, the method returns
    /// zero and preserves the fold's links (STEP-OR-UNCHANGED).
    ///
    /// The caller holds the pool gate and calls this once, after the warm install folds its last lanes and before
    /// the first selection.
    pub(in crate::storage) fn order_restored(&mut self) -> usize {
        let mut members = Vec::with_capacity(self.domain.members as usize);
        let mut at = self.domain.tail;
        while at != POLICY_NONE {
            let slot = at as usize;
            let pair = PortableExpiry {
                deadline_ns: self.deadlines[slot],
                lifetime_ms: self.lifetimes[slot],
            };
            members.push((pair.earliest_ns(), at));
            at = self.records[slot].prev();
        }
        members.sort_unstable();
        let behind = step(&members);
        if behind == 0 {
            return 0;
        }
        for (place, &(_, slot)) in members.iter().enumerate() {
            let toward_tail = match place {
                0 => POLICY_NONE,
                _ => members[place - 1].1,
            };
            let toward_head = members
                .get(place + 1)
                .map_or(POLICY_NONE, |member| member.1);
            self.policy_next[slot as usize] = toward_tail;
            self.records[slot as usize].set_prev(toward_head);
        }
        self.domain.tail = members[0].1;
        self.domain.head = members[members.len() - 1].1;
        self.domain.hand = members[behind].1;
        behind
    }
}

/// Returns the count of `members` behind the hand, or zero when no edge satisfies CONSERVATIVE-STEP. `members`
/// holds `(instant, slot)` in ascending order.
///
/// The stretch length doubles from [`STRETCH_MIN`] until the youngest stretch holds [`DISTINCT`] distinct instants.
/// The youngest edge between two neighbouring stretches that satisfies CONSERVATIVE-STEP is the step.
/// [`settle`] places the inferred boundary at the oldest member of the younger dense stretch. A step requires three
/// full stretches.
pub(super) fn step(members: &[(u64, u32)]) -> usize {
    let n = members.len();
    let mut stretch = STRETCH_MIN;
    loop {
        if n < 3 * stretch {
            return 0;
        }
        if distinct(&members[n - stretch..]) >= DISTINCT {
            break;
        }
        if stretch == STRETCH_MAX {
            return 0;
        }
        stretch *= 2;
    }
    let span = |from: usize| members[from + stretch - 1].0 - members[from].0;
    let wide = |old: u64, young: u64| young > 0 && u128::from(old) >= RATIO * u128::from(young);
    for edge in (2 * stretch..=n - stretch).rev() {
        let young = span(edge);
        if wide(span(edge - stretch), young) && wide(span(edge - 2 * stretch), young) {
            let behind = settle(members, edge, stretch);
            return match (n - behind) * AHEAD >= n {
                true => behind,
                false => 0,
            };
        }
    }
    0
}

fn distinct(members: &[(u64, u32)]) -> usize {
    1 + members
        .windows(2)
        .filter(|pair| pair[0].0 != pair[1].0)
        .count()
}

/// Walks from `edge` toward the tail, one instant's members at a time, and returns the first index of the dense
/// stretch. An instant joins the stretch while it holds at least half the mean members per instant of the stretch
/// above `edge` and lies within two of that stretch's mean steps of the instant above it.
fn settle(members: &[(u64, u32)], edge: usize, stretch: usize) -> usize {
    let young = &members[edge..edge + stretch];
    let instants = distinct(young) as u128;
    let span = u128::from(young[stretch - 1].0 - young[0].0);
    let mut at = members[..edge].partition_point(|member| member.0 < members[edge].0);
    while at > 0 {
        let instant = members[at - 1].0;
        let first = members[..at].partition_point(|member| member.0 < instant);
        let near = u128::from(members[at].0 - instant) * (instants - 1) <= 2 * span;
        let full = 2 * (at - first) as u128 * instants >= stretch as u128;
        if !(near && full) {
            break;
        }
        at = first;
    }
    at
}

#[cfg(test)]
#[path = "instants_tests.rs"]
mod tests;
