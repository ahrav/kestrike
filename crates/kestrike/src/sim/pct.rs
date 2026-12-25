//! A priority selection of each turn's event, as a hook that forces the
//! turn controller's selection: every chain of events holds a priority,
//! the runnable chain of the highest priority runs, and a turn lowers the
//! chain it ran below every other with fixed odds.
//!
//! The turn controller's own selection draws uniformly among the candidates
//! runnable at one instant, afresh at each turn, so a process that offers
//! many candidates takes that many shares of the instant's turns and an
//! order of two processes holds by chance at each turn. PCT schedules
//! threads by priority (Burckhardt, Kothari, Musuvathi and Nagarakatte, *A
//! Randomized Scheduler with Probabilistic Guarantees of Finding Bugs*,
//! ASPLOS 2010): it draws one priority a thread at the start, always runs
//! the runnable thread of the highest priority, and at `d - 1` steps drawn
//! ahead of the run lowers the running thread below every other, which
//! finds a bug of depth `d` among `n` threads and `k` steps with
//! probability at least `1 / (n * k^(d - 1))`. A chain here stands where a
//! thread stands there: the candidates a world's [`Chains`] function gives
//! one number, such as the candidates of one process.
//!
//! The hook draws its change points turn by turn where PCT draws them
//! ahead: each turn lowers the chain it ran with the odds [`Pct::new`] is
//! given, so PCT's `d - 1` changes in `k` turns stand at odds of `d - 1` in
//! `k`, and the hook needs no count of a run's turns. The bound above is
//! PCT's for its own draw, and this module states none. At odds of zero
//! the priorities stand for the whole run. At odds of one in one every
//! turn sends its chain behind every other, which is the round robin of a
//! time-sharing scheduler over the chains, from an order the root draws.
//!
//! A thread has one next step and a chain may offer several candidates, so
//! the hook draws uniformly among the candidates of the chain it runs.
//!
//! Invariants owned by this module:
//!
//! - A selection depends only on the root, the odds, the chains function
//!   and the runnable sets offered up to it: two runs from one root under
//!   one setting make the same selections.
//! - The hook selects a runnable candidate and holds none back past its
//!   instant: the controller still moves the clock only when nothing is
//!   runnable. At odds of one in one a chain that ran stands behind every
//!   other at the next selection, so each chain that stays runnable runs
//!   once before one of them runs twice. At odds of zero a chain whose
//!   candidates run without effect and stay runnable takes every turn of
//!   its instant, and the controller's limit of turns at one time ends the
//!   run.
//! - [`Pct`] forces a selection through [`Chooser::force`] and changes
//!   nothing else, so the selection lands on the run's tape as an ordinary
//!   decision and the tape replays to the same run with no hook.

use std::cell::RefCell;

use super::choice::{Candidate, Chooser};
use super::trace::Event;
use super::turn::{Hook, Turn};
use crate::storage::seeded::SplitMix64;

/// The chain a candidate belongs to: a world gives the candidates of one
/// process one number.
pub(crate) type Chains = fn(&Candidate) -> u64;

/// Separates the hook's draws from the root's other uses.
const DERIVATION: u64 = 0x7063_7421_7063_7421;

/// The odd multiplier that spreads selection counts and chains over the
/// seed's words.
const STEP: u64 = 0x9E37_79B9_7F4A_7C15;

/// A hook that forces each turn's selection to a candidate of the runnable
/// chain of the highest priority and forwards every callback to the hook
/// it wraps. The wrapped hook sees the selection after this one forced it,
/// so a selection it forces itself stands.
pub(crate) struct Pct<H> {
    seed: u64,
    chains: Chains,
    /// A turn lowers the chain it ran with odds of `lower.0` in `lower.1`.
    lower: (u64, u64),
    /// The chains lowered so far, each below every chain not lowered and
    /// below the lowered chains ahead of it.
    lowered: Vec<u64>,
    /// Selections made.
    selections: u64,
    inner: H,
}

impl<H: Hook> Pct<H> {
    /// A hook for a run from `root` over the chains `chains` names, whose
    /// turns each lower the chain they ran with odds of `lower.0` in
    /// `lower.1`.
    ///
    /// # Panics
    ///
    /// If `lower.1` is zero or `lower.0` is above it.
    pub(crate) fn new(root: u64, chains: Chains, lower: (u64, u64), inner: H) -> Self {
        assert!(lower.1 > 0 && lower.0 <= lower.1, "odds {lower:?}");
        Self {
            seed: SplitMix64::new(root ^ DERIVATION).next_u64(),
            chains,
            lower,
            lowered: Vec::new(),
            selections: 0,
            inner,
        }
    }

    /// The wrapped hook.
    pub(crate) fn into_inner(self) -> H {
        self.inner
    }

    /// A chain's priority: a lowered chain's is below every chain's that
    /// was not lowered and below those of the chains lowered ahead of it,
    /// and a chain that was not lowered holds the priority the root draws
    /// for its number.
    fn priority(&self, chain: u64) -> (bool, u64) {
        match self.lowered.iter().position(|lowered| *lowered == chain) {
            Some(at) => (false, u64::MAX - at as u64),
            None => {
                let name = chain.wrapping_add(1).wrapping_mul(STEP);
                (true, SplitMix64::new(self.seed ^ name).next_u64())
            }
        }
    }

    /// The index in `runnable` the next turn selects: a candidate, drawn
    /// uniformly, of the runnable chain of the highest priority. The call
    /// counts one selection and, with the hook's odds, lowers that chain
    /// below every other. `None`, with nothing counted, when nothing is
    /// runnable.
    pub(crate) fn selects(&mut self, runnable: &[Candidate]) -> Option<usize> {
        let chains = self.chains;
        let chain = runnable
            .iter()
            .map(chains)
            .max_by_key(|chain| self.priority(*chain))?;
        let members = || {
            runnable
                .iter()
                .enumerate()
                .filter(|(_, candidate)| chains(candidate) == chain)
        };
        self.selections += 1;
        let mut stream = SplitMix64::new(self.seed ^ self.selections.wrapping_mul(STEP));
        let nth = stream.below(members().count() as u64) as usize;
        let (index, _) = members().nth(nth)?;
        if stream.below(self.lower.1) < self.lower.0 {
            self.lowered.retain(|lowered| *lowered != chain);
            self.lowered.push(chain);
        }
        Some(index)
    }
}

impl<H: Hook> Hook for Pct<H> {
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
        self.inner.turn(choices, turn, events);
    }

    fn stopped(&mut self, chooser: &RefCell<Chooser>) {
        self.inner.stopped(chooser);
    }

    fn select(&mut self, runnable: &[Candidate], chooser: &RefCell<Chooser>) {
        if let Some(index) = self.selects(runnable) {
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
