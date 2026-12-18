//! A record of a fleet run's committed takeovers, and a stand-in that holds a takeover's period back. For each
//! takeover the record holds the verdict that each zone loop of the shard's zone last gave the predecessor's
//! host, the predecessor host's state, and the rounds to the first later `Lost` verdict and named standby. The
//! stand-in runs a takeover's period only once a loop has read the predecessor's host `Lost` for a set number
//! of rounds.
//!
//! The record and the stand-in are thread-local. [`reset`] clears the record when a fleet is seeded, so
//! [`taken`] returns the takeovers of the calling thread's latest run. The stand-in's rounds ([`hold_for`])
//! stay set across runs until the caller clears them.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

use super::hosts::Up;
use crate::failover::records::{Record as _, ShardRecord};
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::Survey;
use crate::storage::store::Key;

/// One takeover period whose compare-and-swap committed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Taken {
    pub(crate) shard: u32,
    /// The host the record named owner before the write.
    pub(crate) pred: u64,
    /// The host the record names owner behind the write.
    pub(crate) succ: u64,
    pub(crate) round: u64,
    /// The rounds from the predecessor host's latest crash, or from the hosts' start, to `round`.
    pub(crate) behind_stop: u64,
    /// The predecessor host's state in `round`.
    pub(crate) up: Up,
    /// The verdict each loop of the shard's zone held for the predecessor's host at its latest survey that read
    /// the zone, in actor order; `None` for a loop with no such survey.
    pub(crate) read: Vec<Option<HostEvidence>>,
    /// The rounds from `round` to the first later survey that read the predecessor's host `Lost`. `Some(0)`
    /// when a loop held that verdict at the takeover.
    pub(crate) lost_behind: Option<u64>,
    /// The rounds from `round` to the first later survey whose shard record, still at this takeover's attempt,
    /// names a standby, and whether that standby is the predecessor's host.
    pub(crate) standby_behind: Option<(u64, bool)>,
}

#[derive(Default)]
struct State {
    /// For each loop and host: the verdict of the loop's latest survey and the round that verdict's run began.
    verdicts: BTreeMap<(usize, u64), (HostEvidence, u64)>,
    /// Each takeover with the attempt its write left in the record.
    taken: Vec<(Taken, u32)>,
    /// The hosts some loop read `Lost` for the stand-in's rounds without a break.
    marked: BTreeSet<u64>,
    /// Each takeover the stand-in held back, once: its shard, predecessor, successor and first held round.
    held: Vec<(u32, u64, u64, u64)>,
}

thread_local! {
    static SEEN: RefCell<State> = RefCell::new(State::default());
    static HOLD: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Sets the stand-in for the calling thread's later runs. With `Some(rounds)`, a takeover's period in a zone
/// that has a loop runs only once some loop of the fleet has read the predecessor's host `Lost` in every survey
/// across `rounds` rounds. With `None`, every period runs.
pub(crate) fn hold_for(rounds: Option<u64>) {
    HOLD.set(rounds);
}

pub(crate) fn hold() -> Option<u64> {
    HOLD.get()
}

pub(super) fn reset() {
    SEEN.with_borrow_mut(|state| *state = State::default());
}

/// The committed takeovers of the calling thread's latest run, in commit order.
pub(crate) fn taken() -> Vec<Taken> {
    SEEN.with_borrow(|state| state.taken.iter().map(|(taken, _)| taken.clone()).collect())
}

/// The takeovers the stand-in held back in the calling thread's latest run, each as its shard, predecessor,
/// successor and first held round.
pub(crate) fn held() -> Vec<(u32, u64, u64, u64)> {
    SEEN.with_borrow(|state| state.held.clone())
}

/// Folds loop `r`'s survey of `round` into the record: its verdict for each host of its zone, the stand-in's
/// marks, and the first `Lost` reading and the first named standby behind each recorded takeover.
pub(super) fn note_survey(r: usize, round: u64, survey: &Survey) {
    let Ok(zone) = &survey.observation().zone else {
        return;
    };
    SEEN.with_borrow_mut(|state| {
        for view in &zone.hosts {
            let host = view.entry.host.get();
            let since = match state.verdicts.get(&(r, host)) {
                Some(&(held, since)) if held == view.verdict => since,
                _ => round,
            };
            state.verdicts.insert((r, host), (view.verdict, since));
            let lost = view.verdict == HostEvidence::Lost;
            if lost && hold().is_some_and(|rounds| round - since >= rounds) {
                state.marked.insert(host);
            }
        }
        let State {
            verdicts, taken, ..
        } = state;
        for (taken, attempts) in taken.iter_mut() {
            let lost = matches!(
                verdicts.get(&(r, taken.pred)),
                Some(&(HostEvidence::Lost, _))
            );
            if taken.lost_behind.is_none() && lost {
                taken.lost_behind = Some(round - taken.round);
            }
            let view = (zone.shards.iter()).find(|view| view.shard.get() == taken.shard);
            let Some(Ok(Some(records))) = view.map(|view| &view.records) else {
                continue;
            };
            let record = &records.record;
            let same = record.owner.get() == taken.succ && record.attempts == *attempts;
            if let (None, true, Some(named)) = (taken.standby_behind, same, record.standby) {
                taken.standby_behind = Some((round - taken.round, named.get() == taken.pred));
            }
        }
    });
}

impl super::Fleet<'_> {
    pub(super) fn stored_shard(&self, at: usize) -> Option<ShardRecord> {
        let store = self.store.0.borrow();
        let item = store.current(&Key::Shard(self.cells[at].placement.shard))?;
        ShardRecord::decode(&item.value).ok()
    }

    fn loops_of(&self, at: usize) -> Vec<usize> {
        let zone = self.cells[at].placement.zone;
        let of_zone = (self.reconcilers.iter()).filter(|actor| actor.zone == zone);
        of_zone.map(|actor| actor.index).collect()
    }

    /// Whether `member`'s takeover period of cell `at` runs under the stand-in. A period is held back, and
    /// counted once in [`held`], while the stand-in is set, the cell's zone has a loop, the record names another
    /// host owner and the stand-in has not marked that host.
    pub(super) fn predecessor_admits(&self, at: usize, member: usize) -> bool {
        if hold().is_none() || self.loops_of(at).is_empty() {
            return true;
        }
        let Some(record) = self.stored_shard(at) else {
            return true;
        };
        let (pred, succ) = (record.owner.get(), self.topology.members[member].host.get());
        let entry = (record.shard.get(), pred, succ);
        SEEN.with_borrow_mut(|state| {
            if pred == succ || state.marked.contains(&pred) {
                return true;
            }
            if !(state.held.iter()).any(|&(shard, from, to, _)| (shard, from, to) == entry) {
                state.held.push((entry.0, entry.1, entry.2, self.round));
            }
            false
        })
    }

    /// Records `member`'s takeover period of cell `at` when its compare-and-swap committed: `before` names
    /// another owner, and the stored record names `member`'s host at a higher attempt of the same generation.
    pub(super) fn predecessor_taken(&self, at: usize, member: usize, before: Option<ShardRecord>) {
        let (Some(before), Some(after)) = (before, self.stored_shard(at)) else {
            return;
        };
        let succ = self.topology.members[member].host;
        let moved = after.owner == succ && before.owner != succ;
        if !moved || after.attempts <= before.attempts || after.generation != before.generation {
            return;
        }
        let pred = before.owner;
        let Some(of) = (self.topology.members.iter()).position(|of| of.host == pred) else {
            return;
        };
        let loops = self.loops_of(at);
        SEEN.with_borrow_mut(|state| {
            let read: Vec<Option<HostEvidence>> = (loops.iter())
                .map(|&r| state.verdicts.get(&(r, pred.get())).map(|&(held, _)| held))
                .collect();
            let taken = Taken {
                shard: after.shard.get(),
                pred: pred.get(),
                succ: succ.get(),
                round: self.round,
                behind_stop: self.round - self.hosts[of].stopped,
                up: self.hosts[of].up,
                lost_behind: read.contains(&Some(HostEvidence::Lost)).then_some(0),
                read,
                standby_behind: None,
            };
            state.taken.push((taken, after.attempts));
        });
    }
}
