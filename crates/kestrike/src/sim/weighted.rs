//! A weighted selection of each turn's event, as a hook that forces the
//! turn controller's selection: first a class of the runnable events, drawn
//! with the odds its kind's share sets, then one candidate of that class,
//! drawn uniformly.
//!
//! The turn controller's own selection draws uniformly among the candidates
//! runnable at one instant, so a kind of event takes the part of an
//! instant's turns that its candidate count gives it. An order of events
//! that needs a seldom-offered kind to run between two often-offered ones
//! then forms in few runs, and a sweep meets the fault behind that order in
//! as few. The shares here are the tilted sampling law of rare-event
//! simulation: the cross-entropy method draws a round of laws around the
//! current one, keeps the laws under which the rare event came most often,
//! and centers the next round on them (Rubinstein, *Optimization of
//! Computer Simulation Models with Rare Events*, European Journal of
//! Operational Research 99(1), 1997). The rare events a fit reads are the
//! runs that catch a sweep's ordering controls, and what it leaves is a
//! [`Shares`] value.
//!
//! A candidate's kind is its first two bytes, the domain and the event
//! code. Its class is its first [`CLASS`] bytes: the domain, the event
//! code, the partition and the client of a cluster world's candidate.
//!
//! Invariants owned by this module:
//!
//! - A selection depends only on the shares, the root, the count of turns
//!   that ran and the runnable set offered: two runs from one root under
//!   equal [`Shares`] make the same selections, on every target, since the
//!   draw is integer arithmetic.
//! - A class is drawn with odds equal to its kind's share, whatever its
//!   candidate count, and each candidate of the drawn class with the same
//!   probability. Equal shares draw every runnable class alike. Each draw
//!   reduces a 64-bit word modulo a count, the shares' sum or the class's
//!   candidates, so a remainder's probability is within 2^-64 of its exact
//!   value.
//! - Every share is at least one, so every runnable class keeps a positive
//!   part of each turn: the hook orders the events of one instant and holds
//!   none back past it, and the controller still moves the clock only when
//!   nothing is runnable.
//! - [`Weighted`] forces a selection through [`Chooser::force`] and changes
//!   nothing else, so the selection lands on the run's tape as an ordinary
//!   decision and the tape replays to the same run with no hook.

use std::cell::RefCell;

use super::choice::{Candidate, Chooser};
use super::trace::Event;
use super::turn::{Hook, Turn};
use crate::storage::seeded::SplitMix64;

/// Leading bytes of a candidate that name its class.
pub(crate) const CLASS: usize = 4;

/// Leading bytes of a candidate that name its kind.
pub(crate) const KIND: usize = 2;

/// Separates the selection's draws from the root's other uses.
const DERIVATION: u64 = 0x7765_6967_6874_2031;

/// The odd multiplier that spreads turn counts over the seed's words.
const STEP: u64 = 0x9E37_79B9_7F4A_7C15;

/// The share of each kind's classes in a turn's selection: the listed
/// kinds' own, and one share for every other kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shares {
    /// Kinds with a share of their own, in the kinds' order.
    listed: Vec<([u8; KIND], u32)>,
    other: u32,
}

impl Shares {
    /// Shares of `other` for every kind but those `listed` names, each of
    /// which takes the share beside it.
    ///
    /// # Panics
    ///
    /// When a share is zero, which would hold a runnable class back for a
    /// whole run, or `listed` names a kind twice.
    pub(crate) fn new(other: u32, listed: &[([u8; KIND], u32)]) -> Self {
        let mut listed = listed.to_vec();
        listed.sort_unstable();
        assert!(
            other > 0 && listed.iter().all(|&(_, share)| share > 0),
            "a share must be positive"
        );
        assert!(
            listed.windows(2).all(|pair| pair[0].0 != pair[1].0),
            "a kind takes one share"
        );
        Self { listed, other }
    }

    /// The share of the class `first` leads.
    fn of(&self, first: &Candidate) -> u64 {
        let [domain, code, ..] = first.0;
        let share = self
            .listed
            .binary_search_by_key(&[domain, code], |&(kind, _)| kind)
            .map_or(self.other, |at| self.listed[at].1);
        u64::from(share)
    }
}

fn class(candidate: &Candidate) -> [u8; CLASS] {
    let [domain, code, partition, client, ..] = candidate.0;
    [domain, code, partition, client]
}

/// The count of leading candidates of `runnable` in its first one's class.
fn members(runnable: &[Candidate]) -> usize {
    let first = class(&runnable[0]);
    runnable
        .iter()
        .take_while(|candidate| class(candidate) == first)
        .count()
}

/// The index in `runnable`, which follows the candidates' total order, that
/// the turn after `turns` turns selects under `shares` and `root`. `None`
/// when nothing is runnable.
pub(crate) fn pick(
    shares: &Shares,
    root: u64,
    turns: u64,
    runnable: &[Candidate],
) -> Option<usize> {
    if runnable.is_empty() {
        return None;
    }
    // The candidates of one class are adjacent, since the class is a prefix
    // of the bytes the order compares. A set holds at most 2^32 classes,
    // one for each value of a class's four bytes, so the sum of their
    // shares fits the word.
    let mut total = 0;
    let mut start = 0;
    while start < runnable.len() {
        total += shares.of(&runnable[start]);
        start += members(&runnable[start..]);
    }
    let seed = SplitMix64::new(root ^ DERIVATION).next_u64();
    let mut stream = SplitMix64::new(seed ^ turns.wrapping_mul(STEP));
    let mut point = stream.below(total);
    let mut start = 0;
    loop {
        let (share, count) = (shares.of(&runnable[start]), members(&runnable[start..]));
        if point < share {
            return Some(start + stream.below(count as u64) as usize);
        }
        point -= share;
        start += count;
    }
}

/// A hook that forces each turn's selection to [`pick`]'s and forwards
/// every callback to the hook it wraps. The wrapped hook sees the selection
/// after this one forced it, so a selection it forces itself stands.
pub(crate) struct Weighted<'s, H> {
    shares: &'s Shares,
    root: u64,
    /// Turns that ran.
    turns: u64,
    inner: H,
}

impl<'s, H: Hook> Weighted<'s, H> {
    pub(crate) fn new(shares: &'s Shares, root: u64, inner: H) -> Self {
        Self {
            shares,
            root,
            turns: 0,
            inner,
        }
    }

    /// The wrapped hook.
    pub(crate) fn into_inner(self) -> H {
        self.inner
    }
}

impl<H: Hook> Hook for Weighted<'_, H> {
    fn begin(&mut self, record: &[u8], choices: &[u8]) {
        self.inner.begin(record, choices);
    }

    fn enter(&mut self) {
        self.inner.enter();
    }

    fn leave(&mut self) {
        self.inner.leave();
    }

    fn clock(&mut self, choices: &[u8], now: u64, events: &[Event]) {
        self.inner.clock(choices, now, events);
    }

    fn turn(&mut self, choices: &[u8], turn: &Turn, events: &[Event]) {
        self.turns += 1;
        self.inner.turn(choices, turn, events);
    }

    fn stopped(&mut self, chooser: &RefCell<Chooser>) {
        self.inner.stopped(chooser);
    }

    fn select(&mut self, runnable: &[Candidate], chooser: &RefCell<Chooser>) {
        if let Some(index) = pick(self.shares, self.root, self.turns, runnable) {
            chooser.borrow_mut().force(index);
        }
        self.inner.select(runnable, chooser);
    }

    fn end(&mut self, choices: &[u8]) {
        self.inner.end(choices);
    }

    fn retains(&self) -> bool {
        self.inner.retains()
    }

    fn halted(&self) -> bool {
        self.inner.halted()
    }
}
