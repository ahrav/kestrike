//! The adjoining choice: among the candidates the hand is about to reach, an eviction step takes the one whose extent's return frees the most placeable units, in place of the hand's own candidate.
//!
//! The headroom stage counts placeable units, each maximal free run's whole charges of `c` units, so a run shorter than `c` counts zero.
//! SIEVE's victims are chosen by their place in the queue, and their extents lie anywhere in the volume: where the traffic is objects far below `c`, each victim returns a short run, and a whole charge forms only where several of them happen to adjoin.
//! A log-structured file system meets the same shape, live blocks scattered over the segments it must empty to write, and its cleaner picks the segment that is cheapest to empty (Rosenblum and Ousterhout, *The Design and Implementation of a Log-Structured File System*, ACM TOCS 10(1), 1992).
//! Here the candidates the hand would take next are equally cold by SIEVE's own test, and the cheap one is the candidate whose units join free units that are already there.
//!
//! Rule. After the hand names its candidate, [`adjoining`] reads the members the hand would reach next, at most the owner's window of them, and for each that SIEVE's test would choose (a resident with the index's anchor as its only right, no abandonment flag and a clear visited bit) asks the allocator what a return of its extent would do: the placeable units it would add, and the free units that lie beside the extent.
//! The step takes the candidate with the most placeable units to add, among equals the one with the most free units beside it, and among those the one the hand reaches first, so the hand's own candidate stands wherever no later one is strictly better.
//! A member that holds a sequence of extents is ranked as adding nothing and adjoining nothing.
//!
//! The walk sets and clears no visited bit. Where the step takes another candidate than the hand's, the hand takes the hand's candidate, so the next step examines it first, and the headroom stage gives the step after such a choice no window: that step is SIEVE's, so the hand's candidate is passed over at most once in a row.
//! Without that bound the hand rests while candidates arrive inside the window faster than its own candidate comes to rank first, and the stage then evicts the newest members while every older member keeps its visited bit.
//!
//! Work. The members walked count as visits with the hand's own, and the allocator's run-end searches are paid as visits beside them. A step whose allowance funds no visit past the hand's reads nothing, and is SIEVE's step; the walk stops once its members and the searches together reach the visits left. The searches of the last candidate read can pass that sum, and the step pays at most the visits its allowance funds.

use std::sync::atomic::Ordering;

use super::evict::{EvictReport, Victim, candidate};
use super::held::Held;
use super::owner::Pool;
use super::policy::{POLICY_NONE, PolicySlot};
use super::tables::Tables;
use super::word;

/// The victim among `first`, the hand's candidate, and the candidates within the next `window` members behind `ahead`, the member the hand rests on past `first`, as the module's rule ranks them, with the visits the allocator's searches counted.
/// The members walked are added to the report's visits; the walk ends at `window` members, at the hand's candidate again, or once the members and the searches together count `visits`.
/// Where another candidate than `first` is taken, the hand and `ahead` take `first` and the report says `adjoined`.
pub(super) fn adjoining(
    tables: &mut Tables<'_>,
    live: &Pool,
    first: Victim,
    ahead: &mut u32,
    (window, visits): (usize, usize),
    report: &mut EvictReport,
) -> (Victim, usize) {
    let records = live.records();
    // A candidate's rank, placeable units before free units beside it, and the visits its two run-end searches counted.
    let rank_of = |tables: &mut Tables<'_>, slot: usize| match Held::decode(records[slot].locator())
    {
        Some(Held::Direct(locator)) => {
            let mut extents = tables.extents();
            (extents.return_gain(locator), extents.visits())
        }
        _ => ((0, 0), 0),
    };
    let home = first.id.slot().0;
    let (rank, mut searches) = rank_of(tables, home);
    let mut best = (rank, None);
    let (mut at, mut walked) = (*ahead, 0);
    while walked < window && walked + searches < visits {
        if at == POLICY_NONE {
            at = tables.domain.tail;
        }
        let slot = at as usize;
        if at == POLICY_NONE || slot == home {
            break;
        }
        walked += 1;
        let current = records[slot].ident.load(Ordering::Relaxed);
        if candidate(current) {
            let (rank, counted) = rank_of(tables, slot);
            searches += counted;
            if rank > best.0 {
                best = (rank, Some((slot, word::incarnation(current))));
            }
        }
        at = records[slot].prev();
    }
    report.visited += walked;
    let victim = match best.1 {
        Some((slot, incarnation)) => {
            tables.queue().set_hand(home as u32);
            *ahead = home as u32;
            report.adjoined = true;
            Victim::read(live, slot, incarnation)
        }
        None => first,
    };
    (victim, searches)
}
