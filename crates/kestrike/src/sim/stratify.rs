//! A two-stage selection of each turn's event, as a hook that forces the
//! turn controller's selection: first a class of the runnable events, then
//! one candidate of that class, each drawn uniformly.
//!
//! The turn controller's own selection draws uniformly among the candidates
//! runnable at one instant, so a kind of event that offers many candidates
//! takes that many shares of the instant's turns. A cluster world offers one
//! candidate for every operation its generator could issue, by key, slot,
//! client and size, beside one for each poll, read and delivery that is
//! ready. While it offers issues they are most of the candidates, so they
//! run ahead of the events that move a request already in flight, and an
//! order that needs such an event between two issues forms seldom. A
//! scheduler that is fair to each process gives a user with many processes
//! the same advantage, and a fair-share scheduler takes it away by dividing
//! the processor among the users first and among one user's processes
//! second (Kay and Lauder, *A Fair Share Scheduler*, Communications of the
//! ACM 31(1), 1988). The classes here are that scheduler's users.
//!
//! A candidate's class is its first [`CLASS`] bytes: the domain, the event
//! code, the partition and the client of a cluster world's candidate, and
//! the domain, the stage and the partition of a disk candidate there, whose
//! fourth byte is zero while the device's acceptance ordinal is below 2^48.
//!
//! Invariants owned by this module:
//!
//! - A selection depends only on the root, the count of turns that ran and
//!   the runnable set offered: two runs from one root make the same
//!   selections.
//! - Each runnable class is drawn with the same probability whatever its
//!   candidate count, and each candidate of the drawn class with the same
//!   probability.
//! - [`Stratified`] forces a selection through [`Chooser::force`] and
//!   changes nothing else, so the selection lands on the run's tape as an
//!   ordinary decision and the tape replays to the same run with no hook.
//! - The hook orders the events of one instant and holds none back past
//!   it: every runnable class keeps a positive share of each turn, and the
//!   controller still moves the clock only when nothing is runnable.

use std::cell::RefCell;

use super::choice::{Candidate, Chooser};
use super::trace::Event;
use super::turn::{Hook, Turn};
use crate::storage::seeded::SplitMix64;

/// Leading bytes of a candidate that name its class.
pub(crate) const CLASS: usize = 4;

/// Separates the selection's draws from the root's other uses.
const DERIVATION: u64 = 0x7374_7261_7461_2031;

/// The odd multiplier that spreads turn counts over the seed's words.
const STEP: u64 = 0x9E37_79B9_7F4A_7C15;

fn class(candidate: &Candidate) -> [u8; CLASS] {
    candidate.0[..CLASS].try_into().expect("a class prefix")
}

/// The index in `runnable`, which follows the candidates' total order, that
/// the turn after `turns` turns selects under `root`: a class drawn
/// uniformly among the classes `runnable` holds, then a candidate drawn
/// uniformly among that class's. `None` when nothing is runnable.
pub(crate) fn pick(root: u64, turns: u64, runnable: &[Candidate]) -> Option<usize> {
    if runnable.is_empty() {
        return None;
    }
    // The candidates of one class are adjacent, since the class is a prefix
    // of the bytes the order compares.
    let classes = 1 + runnable
        .windows(2)
        .filter(|pair| class(&pair[0]) != class(&pair[1]))
        .count();
    let seed = SplitMix64::new(root ^ DERIVATION).next_u64();
    let mut stream = SplitMix64::new(seed ^ turns.wrapping_mul(STEP));
    let drawn = stream.below(classes as u64) as usize;
    let mut start = 0;
    for _ in 0..drawn {
        start += members(&runnable[start..]);
    }
    let member = stream.below(members(&runnable[start..]) as u64) as usize;
    Some(start + member)
}

/// The count of leading candidates of `runnable` in its first one's class.
fn members(runnable: &[Candidate]) -> usize {
    let first = class(&runnable[0]);
    runnable
        .iter()
        .take_while(|candidate| class(candidate) == first)
        .count()
}

/// A hook that forces each turn's selection to [`pick`]'s and forwards
/// every callback to the hook it wraps. The wrapped hook sees the selection
/// after this one forced it, so a selection it forces itself stands.
pub(crate) struct Stratified<H> {
    root: u64,
    /// Turns that ran.
    turns: u64,
    inner: H,
}

impl<H: Hook> Stratified<H> {
    pub(crate) fn new(root: u64, inner: H) -> Self {
        Self {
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

impl<H: Hook> Hook for Stratified<H> {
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
        if let Some(index) = pick(self.root, self.turns, runnable) {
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
