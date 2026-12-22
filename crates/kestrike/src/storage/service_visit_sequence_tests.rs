//! "The return work a visit of `slot` in `pass` covers before it touches the slot: the
//! walk's `bound`, which covers any one extent's return, plus `SEQUENCE_VISIT` for a sequence the pass
//! returns, whose final visit also frees the block." A pass funds a member with its slot bundle
//! (`SERVICE_PER_SLOT`) only once the allowance also covers that return work, and a member it cannot fund is
//! left untouched with the pass's cursor on it.
//!
//! `Walk::work` is private to storage/release.rs, so the test observes it through the public
//! `Storage::service`: what the retired pass does to one slot at a chosen allowance.
//!
//! The fixture. `Storage::service` refuses an allowance below `service_minimum`, and the minimum funds the
//! first member of a pass with room to spare, so the shortfall has to fall on a later member. Each run builds
//! a fresh storage of six slots:
//!
//! - slots 0 through 3 hold retired residents, each still held by its lease. The retired pass holds such a
//!   member in place for its slot bundle alone, `SERVICE_PER_SLOT` steps, and returns nothing;
//! - slot 4 is the slot under test, retired with no right on it: either a sequence of two extents or one
//!   direct extent;
//! - slot 5 holds a parked filling reservation. While a park is counted, the retired pass leaves the park
//!   pass's decision and visit bound unspent, which brings the allowance the retired pass may spend down to
//!   the amounts these tests are about while the call's allowance stays above `service_minimum`.
//!
//! The retired pass therefore reaches slot 4 with the call's allowance less: the call controls
//! (`SERVICE_CONTROLS`), the amount held back for the park pass (two parked probes, a slot bundle, the extent
//! bound and `SEQUENCE_VISIT`), two retired probes (the summary word and the bitmap word) and four slot
//! bundles. Each run picks its allowance so that a stated number of steps is left at that point, makes one
//! `Storage::service` call, and reads what became of slot 4.
//!
//! - Sequence in slot 4, `SERVICE_PER_SLOT + extent_bound + SEQUENCE_VISIT - 1` steps left: the pass stops in
//!   front of the slot. The report says `budget_exhausted` and returns no extent ahead of a final return, the
//!   retired cursor rests on slot 4, and the slot's word, its sequence handle, the two extents in its block
//!   and their units are as they were.
//! - Sequence in slot 4, one step more: the visit runs and returns exactly one extent, the last. The slot
//!   stays retired with its handle and its first extent, and the pass covers every position.
//! - Control, direct extent in slot 4, `SERVICE_PER_SLOT + extent_bound` steps left: the visit runs and
//!   returns the slot whole. One step less leaves it untouched. This pair shows that the fixture's
//!   arithmetic is exact, so the 22 further steps the sequence needs are the sequence visit's and nothing
//!   else's.

use std::sync::atomic::Ordering;

use super::budget::WorkBudget;
use super::release::{
    PARKED_PROBE, RETIRED_PROBE, ReturnOutcome, SEQUENCE_VISIT, SERVICE_CONTROLS, SERVICE_PER_SLOT,
};
use super::sequence_tests::{budget, sequence, storage_with};
use super::service_tests::{resident_at, state};
use super::tables::SlotState;

/// Slots in each run's storage.
const SLOTS: usize = 6;
/// Retired residents ahead of the slot under test, each held by its lease: slots 0 through 3.
const HELD: usize = 4;
/// The slot under test.
const SLOT: usize = 4;
/// The slot of the parked reservation.
const PARKED: usize = 5;

/// What slot 4 holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Holds {
    /// A sequence of two extents.
    Sequence,
    /// One direct extent.
    Direct,
}

/// Slot 4 as one sighting under the pool gate found it.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Sight {
    /// The slot's state.
    state: SlotState,
    /// The slot's record word.
    word: u64,
    /// The bits of the locator the slot's record holds: a direct extent or a sequence handle.
    locator: u64,
    /// The extents the slot's sequence block holds, in order; empty for a direct extent, and `None` when the
    /// block is no longer the slot's.
    block: Option<Vec<u64>>,
    /// How many of the extents the slot held before the call lie in a free run.
    freed: usize,
}

/// What one run observed.
#[derive(Debug)]
struct Observed {
    /// `Storage::service_minimum` of the run's storage.
    minimum: usize,
    /// The allowance the call was given.
    allowance: usize,
    /// The extents slot 4 held before the call.
    extents: Vec<u64>,
    /// Slot 4 before the call.
    before: Sight,
    /// Slot 4 after the call.
    after: Sight,
    /// The call's result: `budget_exhausted`, `partial`, `covered` and `visited` of its report, or the error.
    report: Result<(bool, usize, usize, usize), String>,
    /// The retired pass's cursor after the call.
    cursor: usize,
}

/// Builds the fixture with `holds` in slot 4, gives one `Storage::service` call the allowance that leaves the
/// retired pass `left(extent_bound)` steps when it reaches slot 4, and reads slot 4 before and after. The
/// storage and every right on it end with this call.
fn run(holds: Holds, left: impl Fn(usize) -> usize) -> Observed {
    let storage = storage_with(SLOTS, None);
    let live = storage.live_pool().unwrap();
    let bound = storage.pool_report().unwrap().extent_bound;

    // Slots 0 through 3: retired residents, each held by its lease.
    let mut leases = Vec::new();
    for slot in 0..HELD {
        let (resident, lease) = resident_at(&storage, slot);
        drop(resident);
        leases.push(lease);
    }
    // Slot 4: the slot under test, retired with no right on it.
    live.claim_next(SLOT);
    let reservation = storage.reserve(Some(0), Some(100), &mut budget()).unwrap();
    assert_eq!(
        reservation.id().slot_index(),
        SLOT,
        "premise: the slot under test is slot 4"
    );
    let owner = reservation.id();
    let (handle, extents): (Option<(_, u32)>, Vec<_>) = match holds {
        Holds::Sequence => {
            let object = sequence(&storage, &reservation, 2);
            (Some((object.block, object.count)), object.extents)
        }
        Holds::Direct => {
            let mut access = live.lock().unwrap();
            let locator = access.tables().held_locator(SLOT);
            access.release();
            (None, vec![locator])
        }
    };
    drop(reservation);
    // Slot 5: a parked filling reservation, which the pending-mark counter counts.
    live.claim_next(PARKED);
    let parked = storage.reserve(Some(0), Some(100), &mut budget()).unwrap();
    assert_eq!(
        parked.id().slot_index(),
        PARKED,
        "premise: the parked reservation is slot 5"
    );
    let outcome = storage.return_allocation(parked.release(), &mut WorkBudget::new(0));
    assert_eq!(
        outcome,
        Ok(ReturnOutcome::PendingBudget),
        "premise: the return parks"
    );
    for slot in 0..HELD {
        assert_eq!(
            state(&storage, slot),
            SlotState::Retired,
            "premise: slot {slot} is retired"
        );
    }
    assert_eq!(
        state(&storage, PARKED),
        SlotState::Filling,
        "premise: slot 5 is parked while filling"
    );
    assert_eq!(
        live.telemetry().pending_marks.load(Ordering::Relaxed),
        1,
        "premise: one park is counted"
    );

    let sight = || {
        let word = live.records()[SLOT].ident.load(Ordering::Relaxed);
        let mut access = live.lock().unwrap();
        let mut tables = access.tables();
        let locator = tables.held_locator(SLOT).bits();
        let block = match handle {
            Some((block, count)) => tables
                .blocks()
                .prefix(block, owner, count)
                .ok()
                .map(<[u64]>::to_vec),
            None => Some(Vec::new()),
        };
        let free = tables.extents().free_set();
        let freed = extents
            .iter()
            .filter(|extent| {
                let (start, end) = (
                    extent.start_unit(),
                    extent.start_unit() + u64::from(extent.len_units()),
                );
                free.iter().any(|&(at, len)| at < end && start < at + len)
            })
            .count();
        let cursor = tables.state.cursor_slot;
        access.release();
        let sight = Sight {
            state: state(&storage, SLOT),
            word,
            locator,
            block,
            freed,
        };
        (sight, cursor)
    };

    // What the retired pass spends before it reaches slot 4: the call controls, the park pass's decision and
    // visit bound held back, the summary and bitmap probes, and the four held members' slot bundles.
    let held_back = 2 * PARKED_PROBE + SERVICE_PER_SLOT + bound + SEQUENCE_VISIT;
    let reach = SERVICE_CONTROLS + held_back + 2 * RETIRED_PROBE + HELD * SERVICE_PER_SLOT;
    let allowance = reach + left(bound);

    let (before, _) = sight();
    let report = storage
        .service(&mut WorkBudget::new(allowance))
        .map(|report| {
            (
                report.budget_exhausted,
                report.partial,
                report.covered,
                report.visited,
            )
        })
        .map_err(|error| format!("{error:?}"));
    let (after, cursor) = sight();
    let observed = Observed {
        minimum: storage.service_minimum(),
        allowance,
        extents: extents.iter().map(|extent| extent.bits()).collect(),
        before,
        after,
        report,
        cursor,
    };
    drop(leases);
    observed
}

#[unit_fixture]
/// The premises every run shares: the constants the allowances are written from, an allowance the call's
/// preflight admits, and slot 4 retired with what the run put there.
fn premises(observed: &Observed, holds: Holds) {
    assert_eq!(
        SEQUENCE_VISIT, 22,
        "premise: a sequence visit adds 22 steps"
    );
    assert_eq!(SERVICE_PER_SLOT, 6, "premise: a slot bundle is 6 steps");
    assert!(
        observed.allowance >= observed.minimum,
        "premise: the allowance {} passes the preflight of {}",
        observed.allowance,
        observed.minimum
    );
    assert_eq!(
        observed.before.state,
        SlotState::Retired,
        "premise: slot 4 is retired"
    );
    assert_eq!(
        observed.before.freed, 0,
        "premise: slot 4 holds its extents"
    );
    match holds {
        Holds::Sequence => {
            assert_eq!(
                observed.extents.len(),
                2,
                "premise: the sequence holds two extents"
            );
            assert_eq!(
                observed.before.block.as_deref(),
                Some(&observed.extents[..]),
                "premise: the block holds the sequence's extents"
            );
        }
        Holds::Direct => {
            assert_eq!(
                observed.extents,
                vec![observed.before.locator],
                "premise: slot 4 holds one direct extent"
            );
        }
    }
}

/// One step short of the slot bundle, the extent bound and `SEQUENCE_VISIT`, the retired pass stops in front
/// of the slot that holds a sequence: the cursor rests on it and its word, handle, block and extents are
/// untouched.
#[test]
fn one_step_short_of_the_sequence_visit_leaves_the_slot_untouched() {
    let observed = run(Holds::Sequence, |bound| SERVICE_PER_SLOT + bound + 22 - 1);

    premises(&observed, Holds::Sequence);
    assert_eq!(
        observed.after, observed.before,
        "the unfunded slot's state, word, handle, block and extents are untouched: {observed:?}"
    );
    let (budget_exhausted, partial, covered, visited) = observed.report.clone().unwrap();
    assert_eq!(
        partial, 0,
        "no extent of the sequence is returned: {observed:?}"
    );
    assert!(
        budget_exhausted,
        "the pass reports that it stopped short: {observed:?}"
    );
    assert_eq!(
        observed.cursor, SLOT,
        "the retired cursor rests on the unfunded slot: {observed:?}"
    );
    assert_eq!(
        covered, SLOT,
        "the retired pass covered the four positions before it: {observed:?}"
    );
    // The four held members and the parked slot of the park pass.
    assert_eq!(visited, HELD + 1, "the slot was not visited: {observed:?}");
}

/// With the slot bundle, the extent bound and `SEQUENCE_VISIT` left, the visit runs and returns one extent of
/// the sequence, the last, and leaves the slot retired with its handle and its first extent.
#[test]
fn the_sequence_visit_runs_once_its_return_work_is_covered() {
    let observed = run(Holds::Sequence, |bound| SERVICE_PER_SLOT + bound + 22);

    premises(&observed, Holds::Sequence);
    let (_, partial, covered, visited) = observed.report.clone().unwrap();
    assert_eq!(
        partial, 1,
        "the visit returns one extent ahead of the final return: {observed:?}"
    );
    assert_eq!(
        observed.after.block.as_deref(),
        Some(&observed.extents[..1]),
        "the block keeps the first extent: {observed:?}"
    );
    assert_eq!(
        observed.after.freed, 1,
        "one extent's units are free: {observed:?}"
    );
    assert_eq!(
        observed.after.state,
        SlotState::Retired,
        "the slot stays retired: {observed:?}"
    );
    assert_eq!(
        observed.after.locator, observed.before.locator,
        "the slot keeps its handle: {observed:?}"
    );
    assert_eq!(
        covered, SLOTS,
        "the retired pass covered every position: {observed:?}"
    );
    assert_eq!(visited, HELD + 2, "the slot was visited: {observed:?}");
}

/// The control: a direct extent in the same place is returned with the slot bundle and the extent bound
/// left, and left untouched with one step less. The fixture's arithmetic is therefore exact, and a direct
/// extent's visit asks for no sequence steps.
#[test]
fn a_direct_extent_in_the_same_place_needs_the_bundle_and_the_bound_alone() {
    let funded = run(Holds::Direct, |bound| SERVICE_PER_SLOT + bound);
    let short = run(Holds::Direct, |bound| SERVICE_PER_SLOT + bound - 1);

    premises(&funded, Holds::Direct);
    premises(&short, Holds::Direct);
    assert_eq!(
        funded.after.state,
        SlotState::Free,
        "the funded visit returns the slot: {funded:?}"
    );
    assert_eq!(
        funded.after.freed, 1,
        "the funded visit frees the extent: {funded:?}"
    );
    let (_, partial, covered, visited) = funded.report.clone().unwrap();
    assert_eq!(
        (partial, covered, visited),
        (0, SLOTS, HELD + 2),
        "{funded:?}"
    );

    assert_eq!(
        short.after, short.before,
        "one step less leaves the slot untouched: {short:?}"
    );
    let (budget_exhausted, _, covered, visited) = short.report.clone().unwrap();
    assert!(
        budget_exhausted,
        "the pass reports that it stopped short: {short:?}"
    );
    assert_eq!(
        short.cursor, SLOT,
        "the retired cursor rests on the unfunded slot: {short:?}"
    );
    assert_eq!((covered, visited), (SLOT, HELD + 1), "{short:?}");
}
