//! A lottery selection of each turn's event, as a hook that forces the turn
//! controller's selection: every class of the runnable events holds
//! tickets, one ticket is drawn among those the runnable classes hold, and
//! one candidate of the class that holds it is drawn uniformly.
//!
//! The turn controller's own selection draws uniformly among the candidates
//! runnable at one instant, so a kind of event takes as many shares of the
//! instant's turns as it offers candidates. The clock stands still while an
//! event is runnable, so the shares decide which events run ahead of which:
//! a world that keeps offering an operation which undoes another, as a
//! cancel undoes a read, loses the other's work to the draw before time
//! moves. Lottery scheduling gives each client of a resource tickets and
//! allocates by a lottery, so a client's share is its tickets over the
//! tickets in play, and a currency lets a group divide the tickets it holds
//! among its members (Waldspurger and Weihl, *Lottery Scheduling: Flexible
//! Proportional-Share Resource Management*, OSDI 1994). A class here is
//! such a currency: it holds the tickets its world gives it, and its
//! candidates share them equally.
//!
//! A candidate's class is its first [`CLASS`] bytes. The classes of one
//! runnable set are told apart where its candidates stand in their total
//! order, as [`World::runnable`](super::turn::World::runnable) returns
//! them: the class is a prefix of the bytes that order compares, so the
//! candidates of one class are adjacent.
//!
//! Invariants owned by this module:
//!
//! - A selection depends only on the root, the count of turns that ran, the
//!   runnable set offered and the tickets of its classes: two runs from one
//!   root under one ticket function make the same selections.
//! - A runnable class is drawn in proportion to its tickets among the
//!   tickets the runnable classes hold, whatever its candidate count, and
//!   each candidate of the drawn class with the same probability. Each draw
//!   reduces a 64-bit word modulo the count it draws below, so a share is
//!   off by less than that count over 2^64.
//! - Every class holds at least one ticket, so every runnable candidate
//!   keeps a positive share of each turn: the hook orders the events of one
//!   instant and excludes no order of them, and the controller still moves
//!   the clock only when nothing is runnable.
//! - [`Lottery`] forces a selection through [`Chooser::force`] and changes
//!   nothing else, so the selection lands on the run's tape as an ordinary
//!   decision and the tape replays to the same run with no hook.

use std::cell::RefCell;
use std::num::NonZeroU32;

use super::choice::{Candidate, Chooser};
use super::trace::Event;
use super::turn::{Hook, Turn};
use crate::storage::seeded::SplitMix64;

/// Leading bytes of a candidate that name its class.
pub(crate) const CLASS: usize = 4;

/// The tickets a world gives the class of candidates that starts with
/// these bytes.
pub(crate) type Tickets = fn([u8; CLASS]) -> NonZeroU32;

/// Separates the selection's draws from the root's other uses.
const DERIVATION: u64 = 0x6C6F_7474_6572_7921;

/// The odd multiplier that spreads turn counts over the seed's words.
const STEP: u64 = 0x9E37_79B9_7F4A_7C15;

fn class(candidate: &Candidate) -> [u8; CLASS] {
    candidate.0[..CLASS].try_into().expect("a class prefix")
}

/// The index in `runnable`, which follows the candidates' total order, that
/// the turn after `turns` turns selects under `root`: the class that holds
/// a ticket drawn uniformly among those `tickets` gives the classes of
/// `runnable`, then a candidate drawn uniformly among that class's. `None`
/// when nothing is runnable.
pub(crate) fn pick(
    root: u64,
    turns: u64,
    runnable: &[Candidate],
    tickets: Tickets,
) -> Option<usize> {
    if runnable.is_empty() {
        return None;
    }
    let classes = || runnable.chunk_by(|left, right| class(left) == class(right));
    let held = |members: &[Candidate]| u64::from(tickets(class(&members[0])).get());
    let seed = SplitMix64::new(root ^ DERIVATION).next_u64();
    let mut stream = SplitMix64::new(seed ^ turns.wrapping_mul(STEP));
    let mut ticket = stream.below(classes().map(held).sum());
    let mut start = 0;
    for members in classes() {
        let share = held(members);
        if ticket < share {
            return Some(start + stream.below(members.len() as u64) as usize);
        }
        ticket -= share;
        start += members.len();
    }
    unreachable!("the drawn ticket lies below the tickets the classes hold")
}

/// A hook that forces each turn's selection to [`pick`]'s and forwards
/// every callback to the hook it wraps. The wrapped hook sees the selection
/// after this one forced it, so a selection it forces itself stands.
pub(crate) struct Lottery<H> {
    root: u64,
    tickets: Tickets,
    /// Turns that ran.
    turns: u64,
    inner: H,
}

impl<H: Hook> Lottery<H> {
    pub(crate) fn new(root: u64, tickets: Tickets, inner: H) -> Self {
        Self {
            root,
            tickets,
            turns: 0,
            inner,
        }
    }

    /// The wrapped hook.
    pub(crate) fn into_inner(self) -> H {
        self.inner
    }
}

impl<H: Hook> Hook for Lottery<H> {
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
        if let Some(index) = pick(self.root, self.turns, runnable, self.tickets) {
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
