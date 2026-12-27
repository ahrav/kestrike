//! Batch lookup: `n` ready keys into `n` caller-owned result slots, one
//! independent scalar outcome per key, on one exclusively borrowed
//! registration.
//!
//! A batch of [`SPANNED`] keys or more, a spanned batch, is the scalar
//! lookup applied in input order under one protected interval and, for its
//! hits, one clock sample a group of [`GROUP`] elements (the `lookup`
//! module's `Span`); a narrower batch is the scalar lookup of each key in
//! input order, with a pin and a sample of its own, and the rest of this
//! paragraph states the spanned batch. The first element that reaches its pin
//! enters the interval, every later element observes under it, and it ends
//! behind the last result. Each element makes its own attempts within
//! `retries` and reserves its own credit and right. A hit's bracket reads
//! the cutoff and the shard sequence as the scalar lookup's does and takes
//! no sample: the batch samples once behind the group's last retain and
//! grants each hit whose deadline lies above that sample, which shows the
//! object unexpired at an instant inside its bracket. A hit whose
//! deadline the sample has reached, or a group with no sample, is refunded
//! and looked up again alone, so `Expired` and `ClockUnavailable` come from
//! a bracket with a sample of its own, and such an element pays the scalar
//! charges a second time. A hit that waits for its sample holds its credit
//! and its right, which the scalar order would have returned before the
//! next element where the sample refuses it; so an element that a lease or
//! retain limit refuses behind waiting hits has them settled first and is
//! searched once more, and the limits fall on the elements the scalar order
//! gives them to. Repeated keys acquire
//! distinct rights, never a shared lease. A later element's refusal never
//! touches an earlier element's lease; close or invalidation may land between
//! elements and the elements after it see it as the scalar path does: each
//! element reads the cutoff ahead of its search and in the bracket that
//! ends it. The elements run in input order on the reused scalar scratch,
//! so `BatchMax` bounds the batch width and the lookups one pin stays in
//! place for. An object retired while the batch runs keeps its anchor until
//! the batch returns, and a group's leases are stored once its sample is
//! taken, in input order.
//!
//! Before any element runs, the call is checked as a whole: the width
//! against `BatchMax` (zero without an index) and the output length against
//! the key count, both fixed-size argument checks that cost no budget; then
//! the admission cutoff, so an empty batch after close is `Closed` and an
//! empty batch before it succeeds without hashing or pinning; then the slot
//! checks, prepaid at one comparison each and refused at the first occupied
//! slot without dropping or replacing the lease it holds; then the result
//! writes, prepaid at one update each. A budget that cannot pay either
//! prepayment refuses with the outputs untouched, and a structural refusal
//! reads no key byte and writes no output. The prepayment is accounting: it
//! is what makes the result writes free of any later budget decision.
//!
//! Once the shared budget is spent, each remaining element's lookup refuses
//! `Contended` before hashing anything, or `Closed` once admission has
//! closed, and its result is written like any other; the batch never returns
//! fewer results than keys.
//!
//! What the batch adds is the lookup preparation of the `prepare` module,
//! a [`Preparation`] on the call's stack over this storage: it derives
//! element `i + DEPTH`'s route and stages element
//! `i + STAGE`'s search lines before element `i` runs, keys are hashed in
//! aligned groups of the hasher's lane width, and each element takes the
//! entry derived for its own index and key. Element `i`'s ordinal is `i`.
//! The prologue primes the first `DEPTH` routes and stages the first
//! `STAGE` before element 0 runs, so element 0's reads wait on the misses
//! its own search would take and the elements after it arrive alongside.
//! Each element's key is copied into its context, and its lease carries
//! those bytes; the caller's key slice is read only during the call. The
//! element still reads its summary, copies, validates and acquires under
//! the batch's pin as the scalar path does under its own. Each element debits its
//! guard bundle and its hash charge where the scalar path does, so a budget
//! that cannot pay them refuses `Contended` with the same counters. Routes
//! are derived ahead only while the remaining budget covers one element's
//! guard bundle and hash charge (`AHEAD`), so the routes derived ahead go
//! unused when an earlier element spends the last of that budget.

use super::budget::{WorkBudget, WorkKind};
use super::lease::ExtentLease;
use super::lookup::{LookupError, Span, Unsampled};
use super::os::Platform;
use super::prepare::{AHEAD, Preparation, PreparedLookup};
use super::register::Registration;
use crate::index::Key;

/// The elements of a batch whose hits one clock sample settles: the unsampled
/// hits a batch holds on its stack at once.
const GROUP: usize = 32;

/// The narrowest batch that runs under one interval with one sample a group.
/// A narrower batch runs the scalar lookup of each key: a span's setup and
/// its sample behind stores cost such a batch more than they save it.
pub(super) const SPANNED: usize = 8;

/// One caller-owned result slot: empty on entry, one scalar outcome on a
/// completed batch. A lease is not `Clone`, so a buffer is built as
/// `[const { None }; N]` or with `std::iter::repeat_with(|| None)`.
pub type BatchSlot<'s, P> = Option<Result<ExtentLease<'s, P>, LookupError>>;

/// Why no element of a batch ran. No key byte was read, no output written,
/// no interval pinned and nothing reserved; only the budget may have moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchError {
    /// More keys than `BatchMax`, which is zero without an index.
    TooWide { width: usize, max: usize },
    /// The output slice is not as long as the key slice.
    LengthMismatch { keys: usize, outputs: usize },
    /// Admission is closed.
    Closed,
    /// The budget could not prepay the slot checks and result writes.
    BudgetExhausted,
    /// The output at `index` already holds a result.
    Occupied { index: usize },
}

impl From<super::budget::BudgetExhausted> for BatchError {
    fn from(_: super::budget::BudgetExhausted) -> Self {
        Self::BudgetExhausted
    }
}

impl<'s, P: Platform> Registration<'s, P> {
    /// Looks up every key of `keys` in order into the matching slot of
    /// `outputs`, each through the scalar lookup's path with its own
    /// `retries`, the shared `budget` and its route from the lookahead. See
    /// the module documentation for the checks
    /// that precede the first element and the fill that follows a spent
    /// budget.
    ///
    /// # Errors
    ///
    /// [`BatchError`] before any element runs; every output is then as the
    /// caller passed it.
    pub fn lookup_batch(
        &mut self,
        keys: &[Key],
        outputs: &mut [BatchSlot<'s, P>],
        retries: usize,
        budget: &mut WorkBudget,
    ) -> Result<(), BatchError> {
        let storage = self.storage();
        let max = storage
            .index()
            .map_or(0, |index| index.geometry.batch_max());
        let width = keys.len();
        if width > max {
            return Err(BatchError::TooWide { width, max });
        }
        if outputs.len() != width {
            return Err(BatchError::LengthMismatch {
                keys: width,
                outputs: outputs.len(),
            });
        }
        if storage.is_closed() {
            return Err(BatchError::Closed);
        }
        budget.debit_n(WorkKind::Comparison, width)?;
        if let Some(index) = outputs.iter().position(Option::is_some) {
            return Err(BatchError::Occupied { index });
        }
        budget.debit_n(WorkKind::Update, width)?;
        if width >= SPANNED {
            self.spanned(keys, outputs, retries, budget);
            return Ok(());
        }
        // A narrower batch runs the scalar lookup of each key, with a pin
        // and a sample of its own.
        // `live`: a later element can still pay its guard bundle and a
        // route. Budgets never refill and `close` is permanent, so once less
        // than that remains or an outcome is `Closed`, subsequent elements
        // are refused before reading a route.
        let mut live = budget.remaining() >= AHEAD;
        let mut preparation = Preparation::new(storage);
        if live {
            preparation.prime(keys, 0);
        }
        for (i, (key, slot)) in keys.iter().zip(outputs.iter_mut()).enumerate() {
            #[cfg(test)]
            super::lookup::interpose(super::lookup::Pause::Element);
            let prepared = preparation.take(i, key);
            if live {
                preparation.advance(keys, i);
            }
            let outcome = self.lookup_prepared(&prepared, retries, budget);
            live = budget.remaining() >= AHEAD && !matches!(outcome, Err(LookupError::Closed));
            *slot = Some(outcome);
        }
        Ok(())
    }

    /// The elements of a batch of [`SPANNED`] keys or more, behind the
    /// batch's checks: one protected interval for them all and one clock
    /// sample a group of hits, as the module documentation states. Out of
    /// line, so the narrow batch's loop stays as the scalar lookup's
    /// caller.
    #[inline(never)]
    #[expect(
        clippy::unnecessary_lazy_evaluations,
        reason = "the waiting hits' array is `GROUP` entries, built at a batch's first hit and at no later one"
    )]
    fn spanned(
        &mut self,
        keys: &[Key],
        outputs: &mut [BatchSlot<'s, P>],
        retries: usize,
        budget: &mut WorkBudget,
    ) {
        let storage = self.storage();
        // `live`, as the narrow batch's loop keeps it.
        let mut live = budget.remaining() >= AHEAD;
        let mut preparation = Preparation::new(storage);
        if live {
            preparation.prime(keys, 0);
        }
        let mut span = Span::over(self);
        // The group's unsampled hits, made at a batch's first hit: a batch
        // of misses writes and drops none.
        let mut unsampled: Option<[Option<Unsampled<'s, P>>; GROUP]> = None;
        for (group, (keys_of, slots)) in keys
            .chunks(GROUP)
            .zip(outputs.chunks_mut(GROUP))
            .enumerate()
        {
            // The group's elements below this position whose hits wait for
            // the sample.
            let mut waiting = 0..0;
            for (at, key) in keys_of.iter().enumerate() {
                let i = group * GROUP + at;
                #[cfg(test)]
                super::lookup::interpose(super::lookup::Pause::Element);
                let prepared = preparation.take(i, key);
                if live {
                    preparation.advance(keys, i);
                }
                let found = match span.search_prepared(&prepared, retries, budget) {
                    Err(LookupError::LeaseLimit | LookupError::RetainLimit)
                        if !waiting.is_empty() =>
                    {
                        // A waiting hit that its sample refuses gives back
                        // a credit and a right the scalar order would have
                        // returned ahead of this element: the limit stands
                        // only behind the settlement.
                        let settled = std::mem::replace(&mut waiting, at..at);
                        if let Some(unsampled) = &mut unsampled {
                            settle(
                                &mut span,
                                &keys_of[settled.clone()],
                                &mut slots[settled.clone()],
                                &mut unsampled[settled],
                                retries,
                                budget,
                            );
                        }
                        search_again(&mut span, &prepared, retries, budget)
                    }
                    found => found,
                };
                match found {
                    Ok(hit) => {
                        unsampled.get_or_insert_with(|| [const { None }; GROUP])[at] = Some(hit);
                        if waiting.is_empty() {
                            waiting = at..at + 1;
                        } else {
                            waiting.end = at + 1;
                        }
                        live = budget.remaining() >= AHEAD;
                    }
                    Err(refusal) => {
                        live =
                            budget.remaining() >= AHEAD && !matches!(refusal, LookupError::Closed);
                        slots[at] = Some(Err(refusal));
                    }
                }
            }
            if let Some(unsampled) = &mut unsampled
                && !waiting.is_empty()
            {
                settle(
                    &mut span,
                    &keys_of[waiting.clone()],
                    &mut slots[waiting.clone()],
                    &mut unsampled[waiting],
                    retries,
                    budget,
                );
            }
        }
    }
}

/// The search of an element that a limit refused behind waiting hits, made
/// once more behind their settlement. Out of line: the batch's loop holds
/// one search.
#[cold]
#[inline(never)]
fn search_again<'s, P: Platform>(
    span: &mut Span<'_, 's, P>,
    prepared: &PreparedLookup<'s, P>,
    retries: usize,
    budget: &mut WorkBudget,
) -> Result<Unsampled<'s, P>, LookupError> {
    span.search_prepared(prepared, retries, budget)
}

/// Settles the unsampled hits of `keys`, a run of one group's elements, into
/// their `slots`: one sample behind the retain of each, then each hit's
/// verdict in input order. A slot beside a `None` of `unsampled` keeps the
/// refusal its search stored.
#[inline(never)]
fn settle<'s, P: Platform>(
    span: &mut Span<'_, 's, P>,
    keys: &[Key],
    slots: &mut [BatchSlot<'s, P>],
    unsampled: &mut [Option<Unsampled<'s, P>>],
    retries: usize,
    budget: &mut WorkBudget,
) {
    let now = span.storage().platform.now_ticks_after_stores();
    for ((slot, hit), key) in slots.iter_mut().zip(unsampled).zip(keys) {
        if let Some(hit) = hit.take() {
            *slot = Some(span.settle(now, hit, key, retries, budget));
        }
    }
}
