//! A missing clock sample skips the expiry stage: nothing removed, nothing debited, the cursor unmoved,
//! `clock_unavailable` set.
//!
//! The scenario publishes three residents on a heap platform, with deadlines of 10, 50 and 100 seconds.
//! One `expire_step` funded for a single visit runs at the sample 10 s: it removes the first resident and
//! leaves the expiry cursor off zero. The run then reads the cursor, the pending mark, the domain's counts
//! and every slot's state and incarnation, queues one more sample, calls `expire_step` with a generous
//! budget and reads the same state again. Last it looks both later residents up at a good sample.
//!
//! - `a_missing_sample_skips_the_expiry_stage`: the queued sample is missing (`ticks(&[None])`). The call
//!   returns `Ok` with `clock_unavailable`, no visit and no commit, and a report whose other fields are the
//!   default's beside the pending mark as it stood before the call; the budget's counters equal an unspent
//!   budget's, the state read after the call equals the state read before it, and a lookup at 11 s serves
//!   both unexpired residents.
//! - `a_sample_at_a_deadline_visits_debits_and_removes`: the sibling. The queued sample is 50 s, the second
//!   resident's deadline. The same call visits slots, debits its visits, removes that resident and moves
//!   the cursor, and a lookup at 50 s misses the removed resident and serves the third.
//!
//! Premises, which fail a test under the word "premise": the first step removed the first resident and
//! left the cursor off zero, and the two later residents were Resident before the judged call. Each run
//! decides its observations into values and lets the storage go before a test asserts.

use super::budget::{WorkBudget, WorkCounters};
use super::evict::{Commit, SELECT_MIN};
use super::evict_tests::{generous, ready};
use super::expire::ExpiryReport;
use super::lookup::LookupError;
use super::lookup_tests::{body, key, lookup, publish, ticks};
use super::policy::Domain;
use super::publish_tests::RETRIES;
use super::{SlotIndex, SlotState};

/// One second on the engine's nanosecond timeline.
const SECOND: u64 = 1_000_000_000;

/// The slots of the scenario's storage.
const SLOTS: usize = 8;

/// The deadlines of the three residents, in seconds.
const DEADLINES: [u64; 3] = [10, 50, 100];

/// What the expiry stage may change, as a run reads it.
#[derive(Debug, Clone, PartialEq)]
struct State {
    /// The volume's expiry cursor.
    cursor: usize,
    /// Whether a mark is pending, and the mark's slot and incarnation words.
    mark: (bool, u64, u32),
    /// The domain's list ends, hand and counts.
    domain: Domain,
    /// Every slot's state and incarnation.
    slots: Vec<Option<(SlotState, u32)>>,
}

/// What one run showed.
#[derive(Debug)]
struct Run {
    /// The slot and incarnation of each resident as published.
    published: [(usize, u32); 3],
    /// The slot the first, single-visit step removed.
    first_removed: Option<usize>,
    /// The state before the judged call.
    before: State,
    /// The judged call's report, or `None` for a call that returned an error.
    report: Option<ExpiryReport>,
    /// The slot the judged call removed.
    removed: Option<usize>,
    /// The judged call's budget counters after the call.
    spent: WorkCounters,
    /// The state after the judged call.
    after: State,
    /// The lookups of the second and the third resident at the next good sample.
    lookups: [Result<(), LookupError>; 2],
}

/// The slot a report's commit removed.
fn removed(report: &ExpiryReport) -> Option<usize> {
    match report.commit {
        Some(Commit::Evicted { victim, .. }) => Some(victim.slot_index()),
        _ => None,
    }
}

/// Runs the scenario with `sample` queued for the judged call, a missing sample or one in seconds, and
/// `later`, in seconds, queued for the lookups. Returns what it showed, after the storage ended.
fn run(sample: Option<u64>, later: u64) -> Run {
    let storage = ready(SLOTS);
    let published = [1u8, 2, 3].map(|n| {
        let deadline = DEADLINES[usize::from(n) - 1] * SECOND;
        let id = publish(&storage, key(n), deadline, &body(n));
        (id.slot_index(), id.incarnation())
    });
    let read = || -> State {
        use std::sync::atomic::Ordering::Relaxed;
        let live = storage.live_pool().unwrap();
        let mark = live.pending_mark();
        let mark = (
            mark.is_pending(),
            mark.slot.load(Relaxed),
            mark.incarnation.load(Relaxed),
        );
        let (cursor, domain) = {
            let mut access = live.lock().unwrap();
            let tables = access.tables();
            (tables.state.cursor_expiry, *tables.domain)
        };
        State {
            cursor,
            mark,
            domain,
            slots: (0..SLOTS)
                .map(|slot| storage.slot_state(SlotIndex(slot)))
                .collect(),
        }
    };

    // One funded visit at the first resident's deadline moves the cursor off zero.
    ticks(&storage, &[Some(DEADLINES[0] * SECOND)]);
    let minimum = SELECT_MIN + storage.commit_bundle();
    let first_removed = storage
        .expire_step(&mut WorkBudget::new(minimum))
        .ok()
        .and_then(|report| removed(&report));
    let before = read();

    // The judged call.
    ticks(&storage, &[sample.map(|seconds| seconds * SECOND)]);
    let mut budget = generous();
    let report = storage.expire_step(&mut budget).ok();
    let spent = budget.counters();
    let after = read();
    let removed = report.as_ref().and_then(removed);

    ticks(&storage, &[Some(later * SECOND)]);
    let mut reader = storage.register().unwrap();
    let lookups = [2u8, 3].map(|n| lookup(&mut reader, &key(n), RETRIES).map(|_| ()));
    drop(reader);
    drop(storage);
    Run {
        published,
        first_removed,
        before,
        report,
        removed,
        spent,
        after,
        lookups,
    }
}

#[unit_fixture]
/// Asserts the premises both tests share.
fn assert_premises(run: &Run) {
    assert_eq!(
        run.first_removed,
        Some(run.published[0].0),
        "premise: the single-visit step at 10 s removed the first resident: {run:?}"
    );
    assert_ne!(
        run.before.cursor, 0,
        "premise: the expiry cursor is off zero before the judged call: {run:?}"
    );
    for (slot, incarnation) in &run.published[1..] {
        assert_eq!(
            run.before.slots[*slot],
            Some((SlotState::Resident, *incarnation)),
            "premise: the later residents are Resident before the judged call: {run:?}"
        );
    }
}

/// With no clock sample `expire_step` examines nothing, removes nothing, debits nothing, leaves
/// the cursor unmoved and reports `clock_unavailable`, the pending mark as it stood and no count.
#[test]
fn a_missing_sample_skips_the_expiry_stage() {
    let run = run(None, 11);
    assert_premises(&run);

    let report = run.report.as_ref();
    assert_eq!(
        report.map(|report| report.clock_unavailable),
        Some(true),
        "flag: the call with a missing sample did not return Ok with clock_unavailable: {run:?}"
    );
    assert_eq!(
        (report.map(|report| report.visited), run.removed),
        (Some(0), None),
        "nothing removed: the call with a missing sample examined or removed a slot: {run:?}"
    );
    assert_eq!(
        report.map(|report| report.commit.is_none()),
        Some(true),
        "nothing removed: the call with a missing sample reports a commit: {run:?}"
    );
    assert_eq!(
        run.report,
        Some(ExpiryReport {
            clock_unavailable: true,
            mark_pending: run.before.mark.0,
            ..ExpiryReport::default()
        }),
        "flag: the report of a skipped stage holds a count, a commit or a stop besides clock_unavailable \
         and the mark as it stood: {run:?}"
    );
    assert_eq!(
        run.spent,
        generous().counters(),
        "nothing debited: the budget's counters differ from an unspent budget's: {run:?}"
    );
    assert_eq!(
        run.after.cursor, run.before.cursor,
        "cursor unmoved: the expiry cursor moved: {run:?}"
    );
    assert_eq!(
        run.after, run.before,
        "nothing removed: the pending mark, the domain's counts or a slot changed: {run:?}"
    );
    assert_eq!(
        run.lookups,
        [Ok(()), Ok(())],
        "nothing removed: a lookup at 11 s did not serve an unexpired resident: {run:?}"
    );
}

/// The sibling: the same steps with a good sample at the second resident's deadline. The call visits
/// slots, debits its visits, removes that resident and moves the cursor.
#[test]
fn a_sample_at_a_deadline_visits_debits_and_removes() {
    let run = run(Some(DEADLINES[1]), DEADLINES[1]);
    assert_premises(&run);

    let report = run.report.as_ref();
    assert_eq!(
        report.map(|report| report.clock_unavailable),
        Some(false),
        "sibling: the call with a good sample did not return Ok without clock_unavailable: {run:?}"
    );
    assert!(
        report.is_some_and(|report| report.visited >= 1) && run.spent.visits >= 1,
        "sibling: the call at a resident's deadline visited no slot or debited no visit: {run:?}"
    );
    let (slot, incarnation) = run.published[1];
    assert_eq!(
        run.removed,
        Some(slot),
        "sibling: the call at the second resident's deadline did not remove it: {run:?}"
    );
    assert_ne!(
        run.after.slots[slot],
        Some((SlotState::Resident, incarnation)),
        "sibling: the removed resident's slot is still Resident: {run:?}"
    );
    assert_ne!(
        run.after.cursor, run.before.cursor,
        "sibling: the expiry cursor did not move: {run:?}"
    );
    assert!(
        run.lookups[0] == Err(LookupError::Missing) && run.lookups[1] == Ok(()),
        "sibling: the lookups did not miss the removed resident and serve the third: {run:?}"
    );
}
