//! The expiry sweep: removal never precedes the per-call sample, a missing
//! sample skips the stage, validity stays lookup's, a replacement attempt
//! survives the removal of its expired incumbent, and the persistent cursor
//! resumes and wraps.

use super::admission::Decision;
use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::evict::{Commit, SELECT_CONTROLS, SELECT_MIN, SELECT_PER_VISIT};
use super::evict_tests::{drain, generous, hold_pool_gate_during_commit, ready, release_holder};
use super::expire::{ExpiryReport, sweep};
use super::lookup::LookupError;
use super::lookup_tests::{body, hit_key, key, lookup};
use super::owner::Storage;
use super::publish_tests::{PAGE, RETRIES, TRIES, index_config, storage_config, storage_from};
use super::tables::{SlotIndex, SlotState};
use super::test_platform::TestPlatform;
use super::volume_fixture;
use super::{ExtentLease, FillPublishError};
use crate::index::{IndexConfig, Ratio};

/// One second on the engine's nanosecond timeline: the deadlines and samples
/// here count whole seconds.
const SECOND: u64 = 1_000_000_000;

/// Publishes `n` with a deadline of `deadline` seconds.
fn publish(storage: &Storage<TestPlatform>, n: u8, deadline: u64) -> usize {
    super::lookup_tests::publish(storage, key(n), deadline * SECOND, &body(n)).slot_index()
}

/// As `ready`, with the index at a quarter load, so a table full of
/// residents does not meet `IndexFull` under an unlucky hash key.
fn roomy(slots: usize) -> Storage<TestPlatform> {
    let slot_count = slots;
    let limits = [slots];
    let fills = [2usize];
    let index = IndexConfig {
        fills: &fills,
        load: Ratio {
            numerator: 1,
            denominator: 4,
        },
        ..index_config(&limits, (1, 1), 1)
    };
    let config = StorageConfig {
        lease_limit: 64,
        ..storage_config(slot_count)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    ticks(&storage, &[Some(1)]);
    storage
}

fn expire(storage: &Storage<TestPlatform>) -> super::expire::ExpiryReport {
    storage.expire_step(&mut generous()).unwrap()
}

fn removed(report: &super::expire::ExpiryReport) -> Option<usize> {
    match report.commit {
        Some(Commit::Evicted { victim, .. }) => Some(victim.slot_index()),
        _ => None,
    }
}

/// Queues `samples`, each in seconds.
fn ticks(storage: &Storage<TestPlatform>, samples: &[Option<u64>]) {
    let scaled: Vec<Option<u64>> = samples
        .iter()
        .map(|sample| sample.map(|s| s * SECOND))
        .collect();
    storage.platform.ticks(&scaled);
}

/// The domain's in-flight count and the volume's expiry cursor.
fn in_flight_and_cursor(storage: &Storage<TestPlatform>) -> (u32, usize) {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let tables = access.tables();
    (tables.domain.in_flight, tables.state.cursor_expiry)
}

/// The pool's deadline bound.
fn earliest_deadline(storage: &Storage<TestPlatform>) -> u32 {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let bound = access.tables().state.earliest_deadline;
    assert_eq!(
        live.deadline_bound
            .load(std::sync::atomic::Ordering::Relaxed),
        bound,
        "the published bound is the gate-held bound"
    );
    bound
}

/// Deadline 10 with samples 9, 10 and 11: nothing is removed at 9 and the
/// object is removed at 10 (equality is expired) and at 11. A deadline one
/// past the sample stays. Each call takes exactly one sample however many
/// slots it examines.
#[test]
fn removal_never_precedes_the_sample_and_equality_is_expired() {
    for (sample, expected) in [(9, false), (10, true), (11, true)] {
        let storage = ready(8);
        for n in 1..=4 {
            publish(&storage, n, 100);
        }
        let slot = publish(&storage, 5, 10);
        let late = publish(&storage, 6, 11);
        ticks(&storage, &[Some(sample)]);
        let taken = storage.platform.samples_taken();
        let report = expire(&storage);
        assert_eq!(
            storage.platform.samples_taken(),
            taken + 1,
            "one sample per call"
        );
        assert_eq!(
            removed(&report),
            expected.then_some(slot),
            "sample {sample}"
        );
        let report = expire(&storage);
        assert_eq!(storage.platform.samples_taken(), taken + 2);
        if sample == 11 {
            assert_eq!(removed(&report), Some(late));
        } else {
            assert_eq!(removed(&report), None, "deadline 11 at sample {sample}");
        }
    }
}

/// A missing sample skips the stage: nothing removed, nothing debited, the
/// cursor unmoved, `clock_unavailable` set. An allowance below the minimum
/// refuses before the sample. A busy pool gate refuses after the sample,
/// which is taken before any gate, with the cursor unmoved.
#[test]
fn a_missing_sample_skips_the_stage() {
    let storage = ready(8);
    publish(&storage, 1, 10);
    publish(&storage, 2, 10);
    ticks(&storage, &[Some(10)]);
    let minimum = SELECT_MIN + storage.commit_bundle();
    let taken = storage.platform.samples_taken();
    assert_eq!(
        storage.expire_step(&mut WorkBudget::new(minimum - 1)),
        Err(super::evict::EvictError::BudgetExhausted)
    );
    assert_eq!(
        storage.platform.samples_taken(),
        taken,
        "refused before the sample"
    );
    // One funded visit moves the cursor off zero, removing the expired slot
    // it examined.
    storage.expire_step(&mut WorkBudget::new(minimum)).unwrap();
    let before = in_flight_and_cursor(&storage);
    assert_eq!(before, (1, 1));
    {
        let live = storage.live_pool().unwrap();
        let _gate = live.lock().unwrap();
        let taken = storage.platform.samples_taken();
        assert!(matches!(
            storage.expire_step(&mut generous()),
            Err(super::evict::EvictError::Gate(_))
        ));
        assert_eq!(
            storage.platform.samples_taken(),
            taken + 1,
            "sampled before the gate"
        );
    }
    assert_eq!(in_flight_and_cursor(&storage), before);
    ticks(&storage, &[None]);
    let mut spent = generous();
    let report = storage.expire_step(&mut spent).unwrap();
    assert!(report.clock_unavailable);
    assert_eq!((report.commit, report.visited), (None, 0));
    assert_eq!(spent.counters(), WorkBudget::new(0).counters());
    assert_eq!(in_flight_and_cursor(&storage), before);
}

/// The pending mark's slot and incarnation, read without taking it.
fn pending_identity(storage: &Storage<TestPlatform>) -> (u64, u32) {
    use std::sync::atomic::Ordering::Relaxed;
    let mark = storage.live_pool().unwrap().pending_mark();
    (mark.slot.load(Relaxed), mark.incarnation.load(Relaxed))
}

/// A step that finds no clock reports the pending mark's actual state: with
/// no mark pending it reports none, and with a mark that an eviction parked behind
/// a busy pool gate it reports the mark pending, with no commit and no
/// visits, and the cursor, the mark's identity and the work counters
/// unchanged; a sample below every deadline reports it pending too. Once the clock returns at a deadline, a funded step applies the
/// mark.
#[test]
fn a_missing_clock_reports_the_pending_mark() {
    let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(ready(8)));
    publish(storage, 1, 100);
    publish(storage, 2, 100);
    ticks(storage, &[None]);
    let report = expire(storage);
    assert_eq!(
        (report.clock_unavailable, report.mark_pending),
        (true, false)
    );
    let holder = hold_pool_gate_during_commit(storage);
    let evicted = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    release_holder(holder);
    assert!(evicted.mark_pending, "the busy gate parked the mark");
    let before = (in_flight_and_cursor(storage), pending_identity(storage));
    ticks(storage, &[None]);
    let mut spent = generous();
    let report = storage.expire_step(&mut spent).unwrap();
    assert_eq!(
        (report.clock_unavailable, report.mark_pending),
        (true, true)
    );
    assert_eq!((report.commit, report.visited), (None, 0));
    assert_eq!(spent.counters(), WorkBudget::new(0).counters());
    assert_eq!(
        (in_flight_and_cursor(storage), pending_identity(storage)),
        before
    );
    ticks(storage, &[Some(1)]);
    let report = expire(storage);
    assert_eq!(
        (report.clock_unavailable, report.mark_pending),
        (false, true)
    );
    assert_eq!(
        (in_flight_and_cursor(storage), pending_identity(storage)),
        before,
        "a sample below every deadline leaves the mark"
    );
    ticks(storage, &[Some(100)]);
    let report = expire(storage);
    assert!(!report.clock_unavailable);
    assert!(!report.mark_pending, "the funded step applied the mark");
    assert!(!storage.live_pool().unwrap().pending_mark().is_pending());
    drain(storage);
}

/// The sweep never decides validity: an expired resident the sweep has not
/// reached is refused `Expired` by lookup, and an expired object a reader
/// holds is retained, its bytes readable, until the lease is released; the
/// sweep then removes it, and its block returns only after grace and
/// service.
#[test]
fn an_expired_object_stays_readable_through_a_held_lease() {
    let storage = ready(8);
    let slot = publish(&storage, 1, 10);
    let mut reader = storage.register().unwrap();
    ticks(&storage, &[Some(5)]);
    let lease = lookup(&mut reader, &key(1), RETRIES).unwrap();
    ticks(&storage, &[Some(20)]);
    assert_eq!(
        lookup(&mut reader, &key(1), RETRIES).err(),
        Some(LookupError::Expired),
        "unswept and expired"
    );
    let report = expire(&storage);
    assert_eq!((report.commit, report.held), (None, 1));
    assert_eq!(hit_key(&lease), key(1));
    drop(lease);
    let report = expire(&storage);
    assert_eq!(removed(&report), Some(slot));
    assert_eq!(in_flight_and_cursor(&storage).0, 1, "marked and in flight");
    assert_eq!(
        storage.slot_state(SlotIndex(slot)).unwrap().0,
        SlotState::Retired
    );
    drain(&storage);
    assert_eq!(
        storage.slot_state(SlotIndex(slot)).unwrap().0,
        SlotState::Free
    );
    assert_eq!(in_flight_and_cursor(&storage).0, 0);
}

thread_local! {
    static STORAGE: std::cell::Cell<Option<&'static Storage<TestPlatform>>> =
        const { std::cell::Cell::new(None) };
    static LEASE: std::cell::RefCell<Option<ExtentLease<'static, TestPlatform>>> =
        const { std::cell::RefCell::new(None) };
}

/// A lease taken after the sweep chose its candidate does not stop the
/// removal: the object loses visibility, the reader keeps its bytes, and the
/// block returns only after the release, grace and service.
#[test]
fn a_lease_taken_after_the_choice_keeps_its_bytes_until_release() {
    let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(ready(8)));
    let slot = publish(storage, 1, 10);
    STORAGE.with(|cell| cell.set(Some(storage)));
    super::evict::INTERPOSE_BEFORE_COMMIT.with(|hook| {
        hook.set(Some(|| {
            let storage = STORAGE.with(std::cell::Cell::get).unwrap();
            ticks(storage, &[Some(5)]);
            let lease = lookup(&mut storage.register().unwrap(), &key(1), RETRIES).unwrap();
            LEASE.with(|cell| *cell.borrow_mut() = Some(lease));
        }))
    });
    ticks(storage, &[Some(20)]);
    assert_eq!(removed(&expire(storage)), Some(slot));
    assert_eq!(in_flight_and_cursor(storage).0, 1);
    let lease = LEASE.with(|cell| cell.borrow_mut().take()).unwrap();
    drain(storage);
    assert_eq!(hit_key(&lease), key(1));
    assert_eq!(
        storage.slot_state(SlotIndex(slot)).unwrap().0,
        SlotState::Retired,
        "a right still holds the block"
    );
    drop(lease);
    drain(storage);
    assert_eq!(
        storage.slot_state(SlotIndex(slot)).unwrap().0,
        SlotState::Free
    );
}

/// An expired incumbent whose key has a current replacement attempt is
/// removed with the attempt intact and not revoked; the attempt's later
/// publication is a vacant insert.
#[test]
fn an_expired_incumbent_is_removed_with_its_replacement_attempt_intact() {
    let storage = ready(8);
    let slot = publish(&storage, 1, 10);
    let attempt = super::attempt_tests::begin(&storage, &key(1)).unwrap();
    let serial = attempt.serial();
    ticks(&storage, &[Some(20)]);
    assert_eq!(removed(&expire(&storage)), Some(slot));
    assert!(
        super::attempt_tests::records(&storage).contains(&super::attempt_tests::live(serial)),
        "the attempt is current and not revoked"
    );
    let Decision::Admit(admitted) = storage.decide_admission(Some(4), Some(20)) else {
        panic!("admission refused");
    };
    let buffers = volume_fixture::arena();
    let (mut volume, control) = volume_fixture::attach(&storage, &buffers);
    let mut fill = attempt
        .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut generous())
        .unwrap();
    let payload: Vec<u8> = key(1)[..4].iter().copied().chain([3; 20]).collect();
    volume_fixture::receive_all(&mut fill, &mut volume, &control, &payload, 64);
    volume_fixture::settle(&mut volume, &control);
    ticks(&storage, &[Some(21)]);
    let published: Result<_, FillPublishError> =
        fill.publish(&mut volume, 100 * SECOND, TRIES, &mut generous());
    let lease = published.unwrap();
    assert_eq!(
        volume_fixture::read_back(&mut volume, &control, &lease).bytes,
        payload
    );
    drop(lease);
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(1), RETRIES).unwrap();
    assert_eq!(
        volume_fixture::read_back(&mut volume, &control, &lease).bytes,
        payload
    );
}

/// A run debits one visit bundle per slot it passes: with the one expired
/// resident held by a lease, a funded run passes the whole table, and an
/// allowance for three visits passes three and stops on its budget; each
/// pays the selection controls and its bundles, nothing more. The sample
/// sits at the deadline so the pool's bound does not skip the run.
#[test]
fn a_run_debits_one_visit_bundle_per_slot_passed() {
    let storage = ready(8);
    publish(&storage, 1, 100);
    let mut reader = storage.register().unwrap();
    ticks(&storage, &[Some(1)]);
    let _held = lookup(&mut reader, &key(1), RETRIES).unwrap();
    ticks(&storage, &[Some(100)]);
    let minimum = SELECT_MIN + storage.commit_bundle();
    for (allowance, visits) in [(1 << 16, 8), (minimum + 2 * SELECT_PER_VISIT, 3)] {
        let mut spent = WorkBudget::new(allowance);
        let report = storage.expire_step(&mut spent).unwrap();
        assert_eq!((report.commit, report.visited), (None, visits));
        assert_eq!(report.budget_exhausted, visits < 8);
        assert_eq!(
            allowance - spent.remaining(),
            SELECT_CONTROLS + visits * SELECT_PER_VISIT
        );
        assert_eq!(
            (spent.counters().visits, spent.counters().comparisons),
            (visits, 3 * visits)
        );
    }
}

/// A run that starts near the end of the table passes the end, wraps and
/// continues in the same call up to the slots its allowance funds, then
/// stops on its budget with the cursor past the last slot passed; a
/// candidate on the last funded slot ends the run without a budget stop.
#[test]
fn a_run_wraps_within_one_call_and_stops_at_its_funded_limit() {
    let storage = ready(8);
    let slots: Vec<usize> = [(1, 100), (2, 10), (3, 100)]
        .into_iter()
        .map(|(n, deadline)| publish(&storage, n, deadline))
        .collect();
    assert_eq!(slots, [0, 1, 2], "the fixture's slots");
    ticks(&storage, &[Some(50), Some(50)]);
    let set_cursor = |at: usize| {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        access.tables().state.cursor_expiry = at;
    };
    let four = SELECT_MIN + storage.commit_bundle() + 3 * SELECT_PER_VISIT;
    // From slot 5: slots 5, 6, 7 and 0 are funded; slot 1's expired
    // object lies past the limit.
    set_cursor(5);
    let mut budget = WorkBudget::new(four);
    let report = storage.expire_step(&mut budget).unwrap();
    assert_eq!((report.commit, report.visited), (None, 4));
    assert!(report.wrapped && report.budget_exhausted);
    assert_eq!(in_flight_and_cursor(&storage).1, 1);
    assert_eq!(
        four - budget.remaining(),
        SELECT_CONTROLS + 4 * SELECT_PER_VISIT
    );
    // From slot 6: slots 6, 7, 0 and 1 are funded, and the last is the
    // candidate.
    set_cursor(6);
    let mut budget = WorkBudget::new(four);
    let report = storage.expire_step(&mut budget).unwrap();
    assert_eq!((removed(&report), report.visited), (Some(1), 4));
    assert!(report.wrapped && !report.budget_exhausted);
    assert_eq!(in_flight_and_cursor(&storage), (1, 2));
    drain(&storage);
}

/// The sweep walks four slots per step and the remainder one at a time: an
/// expired resident at any position of a run, in any lane of a step or in
/// the remainder, is the candidate, the run's visits end on it and the
/// cursor rests past it, wrapping when it is the table's last slot.
#[test]
fn the_candidate_ends_the_run_at_every_position_of_steps_and_remainder() {
    for expired in 1..16 {
        let storage = ready(16);
        for n in 0..16u8 {
            let deadline = if usize::from(n) == expired { 10 } else { 100 };
            assert_eq!(publish(&storage, n + 1, deadline), usize::from(n));
        }
        ticks(&storage, &[Some(50)]);
        // From slot 1 the run to the table's end is fifteen slots: three
        // whole steps and three more.
        {
            let live = storage.live_pool().unwrap();
            live.lock().unwrap().tables().state.cursor_expiry = 1;
        }
        let report = expire(&storage);
        assert_eq!(removed(&report), Some(expired), "expired slot {expired}");
        assert_eq!(report.visited, expired, "expired slot {expired}");
        // A candidate on the last slot passes the table's end.
        assert_eq!(report.wrapped, expired == 15, "expired slot {expired}");
        assert!(!report.budget_exhausted);
        assert_eq!(in_flight_and_cursor(&storage), (1, (expired + 1) % 16));
        drain(&storage);
    }
}

/// The cursor persists: a sweep stopped by its allowance resumes where it
/// stopped, and a funded loop wraps and removes every expired slot, each
/// marked and counted in flight. The revisit of a slot behind the cursor
/// after the wrap is shown by the held-lease test.
#[test]
fn a_stopped_sweep_resumes_and_a_funded_loop_removes_every_expired_slot() {
    let storage = ready(16);
    let expired: Vec<usize> = (1..=6).map(|n| publish(&storage, n, 10)).collect();
    for n in 7..=10 {
        publish(&storage, n, 100);
    }
    ticks(&storage, &[Some(50)]);
    let minimum = SELECT_MIN + storage.commit_bundle();
    // One visit's allowance: the sweep examines one slot and stops there.
    let mut short = WorkBudget::new(minimum);
    let first = storage.expire_step(&mut short).unwrap();
    assert_eq!(first.visited, 1);
    let (_, cursor) = in_flight_and_cursor(&storage);
    assert_eq!(cursor, 1, "the cursor rests past the slot examined");
    let mut gone: Vec<usize> = removed(&first).into_iter().collect();
    let mut wrapped = false;
    for _ in 0..40 {
        let mut budget = WorkBudget::new(minimum + 3 * SELECT_PER_VISIT);
        let report = storage.expire_step(&mut budget).unwrap();
        wrapped |= report.wrapped;
        gone.extend(removed(&report));
    }
    gone.sort_unstable();
    let mut want = expired.clone();
    want.sort_unstable();
    assert_eq!(gone, want);
    assert!(wrapped, "the cursor wrapped");
    assert_eq!(in_flight_and_cursor(&storage).0, 6);
    drain(&storage);
    assert_eq!(in_flight_and_cursor(&storage).0, 0);
    let live = storage.live_pool().unwrap();
    assert!(!live.pending_mark().is_pending());
}

/// A sample below every resident's deadline visits nothing: the cursor
/// stays, nothing is removed and the stage is done. The bound starts as the
/// least deadline bound; the pass in which the earliest object went
/// republishes its deadline at the wrap, the next full pass raises the
/// bound to the next deadline, and a later bind with an earlier deadline
/// lowers it.
#[test]
fn a_sample_below_every_deadline_visits_nothing_and_the_bound_follows_the_residents() {
    let storage = ready(8);
    let early = publish(&storage, 1, 10);
    let late = publish(&storage, 2, 100);
    assert_eq!(earliest_deadline(&storage), 10);
    ticks(&storage, &[Some(9)]);
    let report = expire(&storage);
    assert_eq!((report.visited, report.budget_exhausted), (0, false));
    assert_eq!(removed(&report), None);
    assert_eq!(in_flight_and_cursor(&storage), (0, 0));
    ticks(&storage, &[Some(10)]);
    assert_eq!(removed(&expire(&storage)), Some(early));
    // The pass that folded the removed deadline republishes it at its wrap;
    // the next full pass sees only the late object.
    assert!(expire(&storage).wrapped);
    assert_eq!(earliest_deadline(&storage), 10);
    let report = expire(&storage);
    assert_eq!((report.visited, report.wrapped), (8, true));
    assert_eq!(earliest_deadline(&storage), 100);
    assert_eq!(expire(&storage).visited, 0, "skipped at sample 10");
    ticks(&storage, &[Some(99)]);
    assert_eq!(expire(&storage).visited, 0, "skipped below the bound");
    publish(&storage, 4, 200);
    assert_eq!(earliest_deadline(&storage), 100, "a later deadline");
    let middle = publish(&storage, 3, 50);
    assert_eq!(earliest_deadline(&storage), 50);
    ticks(&storage, &[Some(50)]);
    assert_eq!(removed(&expire(&storage)), Some(middle));
    ticks(&storage, &[Some(100)]);
    let mut gone = Vec::new();
    for _ in 0..4 {
        gone.extend(removed(&expire(&storage)));
    }
    assert_eq!(gone, [late]);
    drain(&storage);
}

/// A retirement parked behind a held gate on a leased resident is detached
/// by the first sweep that sights it and never again: the walk meets it on
/// every pass, and later sightings count and emit nothing. The sweeps
/// sample at the deadline, so they visit; the held lease was taken before.
#[test]
fn a_parked_retirement_is_detached_once_by_the_sweep() {
    let storage = ready(4);
    publish(&storage, 1, 100);
    ticks(&storage, &[Some(1)]);
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(1), RETRIES).unwrap();
    ticks(&storage, &[Some(100)]);
    {
        let live = storage.live_pool().unwrap();
        let _gate = live.lock().unwrap();
        super::attempt_tests::invalidate(&storage, &key(1)).unwrap();
    }
    super::probe::arm();
    let first = expire(&storage);
    let second = expire(&storage);
    let events = super::probe::events().events;
    super::probe::disarm();
    assert_eq!((first.detached_seen, second.detached_seen), (1, 0));
    let detached = events
        .iter()
        .filter(|event| matches!(event, super::probe::Event::Detached { .. }))
        .count();
    assert_eq!(detached, 1);
    let live = storage.live_pool().unwrap();
    assert_eq!(live.lock().unwrap().tables().domain.detached, 1);
    drop(lease);
    drain(&storage);
}

/// The walk stops exactly at the one resident it cannot pass wherever that
/// falls, on a full table, which it tests slot by slot, and on one with a
/// free slot, which it tests a block at a time: a lone expired resident at
/// every position of a table long enough for a first slot, whole blocks and
/// a tail is removed with the visits counted up to it, and a lone leased
/// expired one at every position is counted held while the pass visits
/// every slot; its deadline is the sample the pool's bound lets through.
#[test]
fn the_walk_stops_at_a_lone_expired_or_leased_resident_at_every_position() {
    const SLOTS: usize = 27;
    for residents in [SLOTS as u8, SLOTS as u8 - 1] {
        for at in 0..residents {
            let storage = roomy(SLOTS);
            let slots: Vec<usize> = (0..residents)
                .map(|n| publish(&storage, n, if n == at { 10 } else { 100 }))
                .collect();
            ticks(&storage, &[Some(50)]);
            let report = expire(&storage);
            let slot = slots[usize::from(at)];
            assert_eq!(
                removed(&report),
                Some(slot),
                "expired at {at} of {residents}"
            );
            assert_eq!(report.visited, slot + 1, "expired at {at} of {residents}");

            let storage = roomy(SLOTS);
            for n in 0..residents {
                publish(&storage, n, if n == at { 50 } else { 100 });
            }
            let mut reader = storage.register().unwrap();
            ticks(&storage, &[Some(1)]);
            let lease = lookup(&mut reader, &key(at), RETRIES).unwrap();
            ticks(&storage, &[Some(50)]);
            let report = expire(&storage);
            let counted = (report.commit, report.held, report.visited);
            assert_eq!(counted, (None, 1, SLOTS), "leased at {at} of {residents}");
            drop(lease);
        }
    }
}

/// A run that chooses a candidate names the fingerprint of the slot its
/// cursor then rests on when that slot holds an expired resident, and the
/// step hints that fingerprint's bucket for the next removal; a slot whose
/// resident is unexpired yields `None`. The second run, from the cursor the
/// first left, chooses the named resident by its own test.
#[test]
fn a_chosen_candidate_names_the_next_expired_resident() {
    let storage = ready(16);
    let first = publish(&storage, 1, 10);
    let second = publish(&storage, 2, 10);
    let unexpired = publish(&storage, 3, 100);
    assert_eq!((second, unexpired), (first + 1, first + 2));
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let sample = 50 * SECOND;
    let run = |tables: &mut _| {
        let mut report = ExpiryReport::default();
        let mut next = None;
        let chosen = sweep(tables, live, sample, 16, &mut report, &mut next);
        (chosen.map(|victim| victim.id.slot_index()), next)
    };
    let fingerprint = |slot: usize| live.records()[slot].fingerprint();
    assert_eq!(run(&mut tables), (Some(first), Some(fingerprint(second))));
    assert_eq!(run(&mut tables), (Some(second), None));
}

/// How the test plants a bind that skips part of its running-minimum update.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Omit {
    /// The bind as the pool makes it.
    Nothing,
    /// The pass's least and the published bound, with its atomic copy, go back to their values before the bind.
    Both,
    /// Only the pass's least goes back, so the published bound stays lowered.
    PassMinimum,
}

/// A bind behind the expiry cursor mid-pass, the cursor at slot 14 before
/// the pass wraps, with the earliest deadline: once the sample reaches it,
/// the resident is the sweep's candidate within `ceil(count / visits) + 1`
/// calls, `visits` the visits each call's allowance funds and `count` the
/// slot count. A run continues past the wrap within its call, so the walk
/// from the cursor through the wrap to the slot spans at most `count`
/// visits, `slot < cursor`, and `ceil(count / visits)` calls reach it; the
/// extra call covers the step's one error, a bind that lowers the bound
/// after the step's unlocked read. The bind folds its deadline into the
/// pass's running least as well as into the published bound, so the wrap on
/// the way publishes a bound at or below the bind's deadline.
///
/// The sample is the bind's deadline, between it and every other resident's.
/// `omit` undoes part of the bind's update under the pool gate. With
/// `Omit::Both` the step reads a bound above the sample, visits nothing, and
/// the resident is never reached; a sample at or past the other deadlines
/// would run the sweep regardless and mask the fault. With
/// `Omit::PassMinimum` the step runs, and the wrap publishes the pass's
/// least, above the bind's deadline.
fn bind_behind_the_cursor(omit: Omit) {
    const BIND: u64 = 20;
    const LATER: u64 = 100;
    const SAMPLE: u64 = BIND;
    let storage = ready(16);
    let count = storage.live_pool().unwrap().records().len();
    for n in 0..12u8 {
        assert_eq!(publish(&storage, n + 1, LATER), usize::from(n));
    }
    let cursor = 14;
    let before = {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        let tables = access.tables();
        tables.state.cursor_expiry = cursor;
        (tables.state.pass_earliest, tables.state.earliest_deadline)
    };
    let slot = publish(&storage, 13, BIND);
    assert_eq!(slot, 12, "the bind lands behind the cursor");
    assert_eq!(earliest_deadline(&storage), BIND as u32);
    {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        let tables = access.tables();
        match omit {
            Omit::Nothing => {}
            Omit::Both => {
                (tables.state.pass_earliest, tables.state.earliest_deadline) = before;
                live.publish_deadline_bound(before.1);
            }
            Omit::PassMinimum => tables.state.pass_earliest = before.0,
        }
    }
    let minimum = SELECT_MIN + storage.commit_bundle();
    let visits = 3;
    let allowance = minimum + (visits - 1) * SELECT_PER_VISIT;
    let calls = count.div_ceil(visits) + 1;
    ticks(&storage, &vec![Some(SAMPLE); calls]);
    let mut wrapped = false;
    for call in 1..=calls {
        let report = storage
            .expire_step(&mut WorkBudget::new(allowance))
            .unwrap();
        if report.wrapped {
            wrapped = true;
            assert!(
                earliest_deadline(&storage) <= BIND as u32,
                "call {call}: the wrap published a bound above the bind's deadline"
            );
        }
        if removed(&report) == Some(slot) {
            assert!(wrapped, "the slot behind the cursor follows the wrap");
            drain(&storage);
            return;
        }
        assert_eq!(removed(&report), None, "call {call}: {report:?}");
        if omit != Omit::Both {
            assert_eq!(report.visited, visits, "call {call} visits what it funds");
        }
    }
    panic!("the bound resident behind the cursor was not the candidate within {calls} calls");
}

#[test]
fn an_earlier_deadline_bound_behind_the_cursor_expires_within_one_revisit() {
    bind_behind_the_cursor(Omit::Nothing);
}

#[test]
#[should_panic(expected = "was not the candidate within 7 calls")]
fn negative_control_an_omitted_running_minimum_keeps_the_bind_behind_the_cursor() {
    bind_behind_the_cursor(Omit::Both);
}

#[test]
#[should_panic(expected = "call 1: the wrap published a bound above the bind's deadline")]
fn negative_control_an_omitted_pass_minimum_raises_the_bound_at_the_wrap() {
    bind_behind_the_cursor(Omit::PassMinimum);
}

/// The key number `n`, apart from every key of [`key`].
fn wide(n: u32) -> [u8; 32] {
    let mut key = [0xA5; 32];
    key[..4].copy_from_slice(&n.to_le_bytes());
    key
}

/// Publishes an object under the key [`wide`] gives `n`, with a deadline of
/// `deadline` seconds.
fn publish_wide(storage: &Storage<TestPlatform>, n: u32, deadline: u64) -> usize {
    super::lookup_tests::publish(storage, wide(n), deadline * SECOND, &body(1)).slot_index()
}

/// Every expiry zone's word.
fn zones(storage: &Storage<TestPlatform>) -> Vec<u32> {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    access.tables().expiry_zones.to_vec()
}

/// Four zones of 64 slots, every slot resident: slot 100, in the second
/// zone, with deadline 10 and every other slot with deadline 1000, under a
/// sample of 50. A zone whose word lies ahead of the sample costs one visit
/// and its 64 slots pass; the zone of slot 100 is examined slot by slot
/// until a scan of all of it has met no deadline below 1000, and from then
/// on costs one visit too. The counts reject a walk that examines the slots
/// of a zone whose word lies ahead: such a walk visits 101 slots in the first
/// call. The second call owes the index a sweep of the table's 256 slots and
/// pays it with the 256 slots it passed; a payment in its 67 visits leaves
/// 189 owed.
#[test]
fn a_zone_whose_word_lies_ahead_of_the_sample_costs_one_visit() {
    let storage = roomy(256);
    for n in 0..256u32 {
        let deadline = if n == 100 { 10 } else { 1000 };
        assert_eq!(publish_wide(&storage, n, deadline), n as usize);
    }
    assert_eq!(zones(&storage), [1000, 10, 1000, 1000]);
    ticks(&storage, &[Some(50)]);
    // The first zone at one visit, then slots 64 to 100.
    let report = expire(&storage);
    assert_eq!(
        (removed(&report), report.visited, report.passed),
        (Some(100), 38, 101)
    );
    // Slots 101 to 127 end the zone's scan, whose least holds the removed
    // deadline; the third and the fourth zone at one visit each; past the
    // wrap the first zone at one visit and slots 64 to 100, where the pass
    // over the table's 256 slots ends.
    super::owner_fixture::ask_sweep(&storage);
    let owed = || {
        let live = storage.live_pool().unwrap();
        live.sweep_owed.load(std::sync::atomic::Ordering::Relaxed)
    };
    assert_eq!(owed(), 256, "the index is owed a sweep of every slot");
    let report = expire(&storage);
    assert_eq!(owed(), 0, "the slots the call passed pay the owed sweep");
    assert_eq!(
        (removed(&report), report.visited, report.passed),
        (None, 27 + 2 + 1 + 37, 256)
    );
    assert!(report.wrapped && !report.budget_exhausted);
    assert_eq!(zones(&storage), [1000, 10, 1000, 1000]);
    assert_eq!(earliest_deadline(&storage), 10);
    // Slots 101 to 127 end a scan of the zone that met no deadline below
    // 1000; then the third, the fourth, the first and the second zone cost
    // one visit each.
    let report = expire(&storage);
    assert_eq!(
        (removed(&report), report.visited, report.passed),
        (None, 27 + 4, 27 + 4 * 64)
    );
    assert_eq!(zones(&storage), [1000; 4]);
    assert_eq!(earliest_deadline(&storage), 1000);
    assert_eq!(expire(&storage).visited, 0, "the bound lies ahead");
    drain(&storage);
}

/// What a negative control of the zones' words leaves undone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ZoneOmit {
    Nothing,
    /// The bind's deadline stays out of the least of the zone under scan.
    RunningLeast,
    /// The bind's deadline stays out of its zone's word.
    Word,
}

/// The sweep's calls at the sample `sample` until one removes `slot`.
///
/// # Panics
///
/// When four calls removed nothing, or a call removed another slot.
fn removed_within_four_calls(storage: &Storage<TestPlatform>, sample: u64, slot: usize) {
    ticks(storage, &[Some(sample)]);
    for call in 1..=4 {
        let report = expire(storage);
        if removed(&report) == Some(slot) {
            drain(storage);
            return;
        }
        assert_eq!(removed(&report), None, "call {call}: {report:?}");
    }
    panic!("the resident bound into the zone was not removed within 4 calls");
}

/// A bind behind the cursor inside the zone the walk is scanning, with a
/// deadline below every deadline that scan has met: the walk rests at slot
/// 70 of the second zone, whose scan entered at slot 64 and met deadline
/// 100 alone, and the bind lands in slot 67 with deadline 20. The bind
/// folds its deadline into the scan's least, so the word the scan publishes
/// at the zone's last slot is 20 and a sample of 20 examines the zone.
/// With `ZoneOmit::RunningLeast` the scan publishes 100, and the sweep
/// passes the zone whole at a sample of 20.
fn bind_into_the_zone_under_scan(omit: ZoneOmit) {
    const EARLY: u64 = 10;
    const BIND: u64 = 20;
    const LATER: u64 = 100;
    let storage = roomy(192);
    for n in 0..67u32 {
        let deadline = if n == 64 { EARLY } else { LATER };
        assert_eq!(publish_wide(&storage, n, deadline), n as usize);
    }
    ticks(&storage, &[Some(EARLY)]);
    // The first zone at one visit, and slot 64, which leaves.
    let report = expire(&storage);
    assert_eq!((removed(&report), report.visited), (Some(64), 2));
    // Slots 65 to 127 end the zone's scan, which publishes the removed
    // deadline; the third zone at one visit; past the wrap the first zone
    // at one visit and slot 64, where the pass over the table ends. The
    // second zone's word still holds 10, so its scan starts again.
    let report = expire(&storage);
    assert_eq!((removed(&report), report.visited), (None, 63 + 1 + 1 + 1));
    // Five visits pass slots 65 to 69, and the walk rests inside the zone.
    let five = SELECT_MIN + storage.commit_bundle() + 4 * SELECT_PER_VISIT;
    let report = storage.expire_step(&mut WorkBudget::new(five)).unwrap();
    assert_eq!((removed(&report), report.visited), (None, 5));
    assert_eq!(in_flight_and_cursor(&storage).1, 70);
    let least = |storage: &Storage<TestPlatform>| {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        access.tables().state.zone_earliest
    };
    let before = least(&storage);
    assert_eq!(
        u64::from(before),
        LATER,
        "the scan met the later deadline alone"
    );
    let slot = publish_wide(&storage, 1000, BIND);
    assert_eq!(slot, 67, "the bind lands behind the cursor, in its zone");
    assert_eq!(u64::from(least(&storage)), BIND);
    if omit == ZoneOmit::RunningLeast {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        access.tables().state.zone_earliest = before;
    }
    // Slots 70 to 127 end the scan, the third zone costs one visit, and
    // past the wrap the first and the second zone cost one visit each: the
    // sample lies below the bind's deadline.
    let report = expire(&storage);
    assert_eq!((removed(&report), report.visited), (None, 58 + 3));
    removed_within_four_calls(&storage, BIND, slot);
}

#[test]
fn a_bind_into_the_zone_under_scan_expires_within_one_revisit() {
    bind_into_the_zone_under_scan(ZoneOmit::Nothing);
}

#[test]
#[should_panic(expected = "the resident bound into the zone was not removed within 4 calls")]
fn negative_control_an_omitted_running_least_passes_the_bind_s_zone_whole() {
    bind_into_the_zone_under_scan(ZoneOmit::RunningLeast);
}

/// A bind into a zone that has held no resident, behind a first zone whose
/// deadlines lie ahead: the bind folds its deadline into the zone's word,
/// and a sample at the deadline examines the zone. With `ZoneOmit::Word`
/// the word stays at `u32::MAX` and the sweep passes the zone whole.
fn bind_into_a_zone_whose_word_lies_ahead(omit: ZoneOmit) {
    const BIND: u64 = 20;
    const LATER: u64 = 100;
    let storage = roomy(128);
    for n in 0..64u32 {
        assert_eq!(publish_wide(&storage, n, LATER), n as usize);
    }
    assert_eq!(zones(&storage), [LATER as u32, u32::MAX]);
    let slot = publish_wide(&storage, 64, BIND);
    assert_eq!(slot, 64, "the bind lands in the second zone");
    assert_eq!(zones(&storage), [LATER as u32, BIND as u32]);
    if omit == ZoneOmit::Word {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        access.tables().expiry_zones[1] = u32::MAX;
    }
    removed_within_four_calls(&storage, BIND, slot);
}

#[test]
fn a_bind_lowers_its_zone_s_word_to_its_deadline() {
    bind_into_a_zone_whose_word_lies_ahead(ZoneOmit::Nothing);
}

#[test]
#[should_panic(expected = "the resident bound into the zone was not removed within 4 calls")]
fn negative_control_an_omitted_zone_word_passes_the_bind_s_zone_whole() {
    bind_into_a_zone_whose_word_lies_ahead(ZoneOmit::Word);
}

/// Three zones under a sample of 50: slot 3 with deadline 10 and no lease,
/// slot 70 with deadline 100 under a lease, and slot 130 with deadline 10
/// under a lease taken ahead of that deadline. The second zone's word lies
/// ahead of the sample, so the walk passes the zone at one visit and sights
/// no lease there. The sample has reached the third zone's word, so the walk
/// examines the zone, counts the lease on its expired resident and leaves
/// the resident, which a call behind the lease's release removes. A walk
/// that examines the second zone counts two leases.
#[test]
fn a_lease_is_counted_in_a_zone_the_walk_examines_and_in_no_zone_it_passes_whole() {
    let storage = roomy(192);
    for n in 0..131u32 {
        let deadline = if n == 3 || n == 130 { 10 } else { 100 };
        assert_eq!(publish_wide(&storage, n, deadline), n as usize);
    }
    assert_eq!(zones(&storage), [10, 100, 10]);
    ticks(&storage, &[Some(5)]);
    let mut ahead = storage.register().unwrap();
    let mut reached = storage.register().unwrap();
    let _living = lookup(&mut ahead, &wide(70), RETRIES).unwrap();
    let held = lookup(&mut reached, &wide(130), RETRIES).unwrap();
    ticks(&storage, &[Some(50)]);
    // Slots 0 to 3, and slot 3 leaves.
    let report = expire(&storage);
    assert_eq!(
        (removed(&report), report.visited, report.held),
        (Some(3), 4, 0)
    );
    // Slots 4 to 63; the second zone at one visit; the third zone's 64
    // slots, the leased slot 130 among them; past the wrap slots 0 to 3,
    // where the pass over the table ends.
    let report = expire(&storage);
    assert_eq!(
        (removed(&report), report.visited, report.held),
        (None, 60 + 1 + 64 + 4, 1)
    );
    assert_eq!(
        storage.slot_state(SlotIndex(130)).unwrap().0,
        SlotState::Resident
    );
    drop(held);
    removed_within_four_calls(&storage, 50, 130);
}

/// Churn over 200 slots, three whole zones and a part of a fourth, against
/// the test's own record of each resident's deadline: binds with deadlines a
/// few seconds ahead or far ahead land between the sweep's calls, whose
/// allowances fund one to seven visits. At every second the calls run until
/// one visits nothing. The folds a bind makes have their own cases and
/// controls above; this case holds what the sweep leaves behind it.
/// Each removal is of a recorded resident whose deadline the sample has
/// reached, after each call every zone's word is at or below every recorded
/// deadline of the zone, and when the calls end no recorded deadline at or
/// below the sample is left.
#[test]
fn across_zones_the_sweep_removes_each_expired_resident_and_no_other() {
    use super::seeded::SplitMix64;
    use std::collections::BTreeMap;

    const SLOTS: usize = 200;
    const FAR: u64 = 1_000_000;
    let storage = roomy(SLOTS);
    let minimum = SELECT_MIN + storage.commit_bundle();
    let mut rng = SplitMix64::new(0x5EED_0F20);
    // Each resident's slot and deadline, as the binds and removals gave them.
    let mut residents: BTreeMap<usize, u64> = BTreeMap::new();
    let mut serial = 0u32;
    let mut removals = 0;
    let mut bind = |residents: &mut BTreeMap<usize, u64>, rng: &mut SplitMix64, now: u64| {
        if residents.len() + 8 > SLOTS {
            return;
        }
        let deadline = match rng.below(4) {
            0 => FAR,
            _ => now + 1 + rng.below(6),
        };
        let slot = publish_wide(&storage, serial, deadline);
        serial += 1;
        assert_eq!(
            residents.insert(slot, deadline),
            None,
            "slot {slot} was free"
        );
    };
    let bounded = |residents: &BTreeMap<usize, u64>, now: u64| {
        let words = zones(&storage);
        for (&slot, &deadline) in residents {
            let word = u64::from(words[slot / 64]);
            assert!(
                word <= deadline,
                "second {now}: zone {} holds {word} above slot {slot}'s deadline {deadline}",
                slot / 64
            );
        }
    };
    for now in 2..120u64 {
        for _ in 0..rng.below(12) {
            bind(&mut residents, &mut rng, now);
        }
        ticks(&storage, &[Some(now)]);
        let mut calls = 0;
        loop {
            let visits = 1 + rng.below(7) as usize;
            let allowance = minimum + (visits - 1) * SELECT_PER_VISIT;
            let report = storage
                .expire_step(&mut WorkBudget::new(allowance))
                .unwrap();
            calls += 1;
            assert!(calls < 4096, "second {now}: the calls end");
            if let Some(slot) = removed(&report) {
                let deadline = residents.remove(&slot);
                assert!(
                    deadline.is_some_and(|deadline| deadline <= now),
                    "second {now}: slot {slot} left with deadline {deadline:?}"
                );
                removals += 1;
                drain(&storage);
            }
            bounded(&residents, now);
            if report.visited == 0 && report.commit.is_none() {
                break;
            }
            if rng.below(3) == 0 {
                bind(&mut residents, &mut rng, now);
            }
        }
        let left: Vec<_> = residents
            .iter()
            .filter(|&(_, &deadline)| deadline <= now)
            .collect();
        assert_eq!(left, [], "second {now}: expired residents the sweep left");
    }
    assert!(removals > 200, "the churn removed {removals} residents");
    drain(&storage);
}

#[test]
fn a_failed_write_mark_on_a_resident_word_stops_the_scan_and_poisons_the_gate() {
    use super::gate::GateError;
    use super::word::{RANGE_DROPPED, WRITE_FAILED, WRITE_MARKS};
    for (marked, planted) in [
        (None, 0),
        (Some(0), WRITE_FAILED),
        (Some(2), WRITE_FAILED),
        (Some(0), RANGE_DROPPED),
        (Some(2), RANGE_DROPPED),
        (Some(0), WRITE_MARKS),
        (Some(2), WRITE_MARKS),
    ] {
        let storage = ready(8);
        let slots: Vec<usize> = (1..=4).map(|n| publish(&storage, n, 100)).collect();
        let due = publish(&storage, 5, 10);
        let live = storage.live_pool().unwrap();
        if let Some(at) = marked {
            live.edit_word(slots[at], |word| word | planted);
        }
        ticks(&storage, &[Some(10)]);
        let stepped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            storage.expire_step(&mut generous()).unwrap()
        }));
        match (marked, stepped) {
            (None, Ok(report)) => {
                assert_eq!(removed(&report), Some(due), "the unmarked scan removes");
            }
            (Some(_), Err(_)) => assert!(
                matches!(live.try_lock_quiet(), Err(GateError::Poisoned)),
                "{marked:?}, {planted:x}: the stop's panic poisons the gate"
            ),
            (_, stepped) => panic!(
                "{marked:?}, {planted:x}: the scan ended {:?}",
                stepped.is_ok()
            ),
        }
    }
}

/// Like `roomy`, `joined` uses address-order placement when `best_fit` is
/// false and best-fit placement when `best_fit` is true.
fn joined(slots: usize, best_fit: bool) -> Storage<TestPlatform> {
    let limits = [slots];
    let fills = [2usize];
    let index = IndexConfig {
        fills: &fills,
        load: Ratio {
            numerator: 1,
            denominator: 4,
        },
        ..index_config(&limits, (1, 1), 1)
    };
    let mut config = StorageConfig {
        lease_limit: 64,
        ..storage_config(slots)
    };
    config.volume.write_join = super::layout::IO_UNIT as u32;
    config.volume.best_fit = best_fit;
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    ticks(&storage, &[Some(1)]);
    storage
}

fn joining(slots: usize) -> Storage<TestPlatform> {
    joined(slots, false)
}

/// Five residents of deadline 10 on a storage of 16 slots, in an order a
/// slot walk from the expiry cursor does not visit them in: two are
/// published, two of deadline 5 behind them leave at sample 5, which rests
/// the cursor past their slots, a third is published between, and two more
/// once the removals returned. Returns the five slots in publication order.
fn out_of_slot_order(storage: &Storage<TestPlatform>) -> Vec<usize> {
    let mut slots = vec![publish(storage, 1, 10), publish(storage, 2, 10)];
    let early = [publish(storage, 3, 5), publish(storage, 4, 5)];
    slots.push(publish(storage, 5, 10));
    ticks(storage, &[Some(5)]);
    for slot in early {
        assert_eq!(removed(&expire(storage)), Some(slot), "premise");
        drain(storage);
    }
    slots.push(publish(storage, 6, 10));
    slots.push(publish(storage, 7, 10));
    let cursor = in_flight_and_cursor(storage).1;
    let mut walk = slots.clone();
    walk.sort_unstable_by_key(|&slot| (slot + 16 - cursor) % 16);
    assert_ne!(walk, slots, "premise: a walk from slot {cursor}");
    slots
}

/// With either placement policy, each call to `expire` visits one resident
/// and removes the next resident in publication order. `out_of_slot_order`
/// makes publication order differ from slot order.
#[test]
fn on_a_volume_that_joins_its_writes_the_expired_leave_in_queue_order() {
    for best_fit in [false, true] {
        let storage = joined(16, best_fit);
        let slots = out_of_slot_order(&storage);
        ticks(&storage, &[Some(10)]);
        let mut left = Vec::new();
        for _ in 0..slots.len() {
            let report = expire(&storage);
            assert_eq!(report.visited, 1, "best fit {best_fit}: {report:?}");
            left.push(removed(&report).expect("an expired member"));
            drain(&storage);
        }
        assert_eq!(left, slots, "best fit {best_fit}");
        assert_eq!(removed(&expire(&storage)), None);
    }
}

/// The oldest member's deadline lies ahead of the sample and four younger
/// members are expired. The steps remove the four, in the slot walk's
/// ascending order, and the oldest member is served afterwards. A scan that
/// takes the oldest member whatever its deadline removes a living object,
/// and one that ends the step at a living oldest member removes none.
#[test]
fn a_living_oldest_member_stays_and_the_slot_walk_takes_the_expired_behind_it() {
    let storage = joining(16);
    publish(&storage, 1, 100);
    let mut expired: Vec<usize> = (2..=5).map(|n| publish(&storage, n, 10)).collect();
    expired.sort_unstable();
    ticks(&storage, &[Some(10)]);
    let mut left = Vec::new();
    for _ in 0..4 {
        left.push(removed(&expire(&storage)).expect("an expired member"));
        drain(&storage);
    }
    assert_eq!(left, expired);
    assert_eq!(removed(&expire(&storage)), None);
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(1), RETRIES).expect("the living member is served");
    assert_eq!(hit_key(&lease), key(1));
}

/// The oldest member is expired and leased. Each step counts it held, passes
/// it and takes the oldest expired member behind it, so the four behind it
/// leave in the order of their publications; the leased member leaves once
/// its lease ends. A scan that ends at a retained member leaves the four to
/// the slot walk from the cursor.
#[test]
fn the_scan_passes_a_leased_oldest_member_to_the_expired_behind_it() {
    let storage = joining(16);
    let slots = out_of_slot_order(&storage);
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(1), RETRIES).unwrap();
    ticks(&storage, &[Some(10)]);
    for &behind in &slots[1..] {
        let report = expire(&storage);
        assert_eq!((report.visited, report.held), (2, 1), "{report:?}");
        assert_eq!(removed(&report), Some(behind));
        drain(&storage);
    }
    assert_eq!(hit_key(&lease), key(1));
    drop(lease);
    assert_eq!(removed(&expire(&storage)), Some(slots[0]));
}

/// A full table of `5 + living` slots whose oldest member lives. Behind it
/// the queue holds the first member of deadline 10, `living` members of
/// deadline 100, and three more of deadline 10 in returned slots: the second
/// and the third in the slots two members of deadline 3 left at sample 3,
/// and the fourth in the slot between them, which a member of deadline 4
/// left at sample 4. Returns the four slots in publication order. The hand
/// rests on the first of them, which stood behind each of the three victims.
fn behind_a_living_oldest(storage: &Storage<TestPlatform>, living: u8) -> Vec<usize> {
    publish(storage, 1, 100);
    let early = [
        publish(storage, 2, 3),
        publish(storage, 3, 4),
        publish(storage, 4, 3),
    ];
    let mut slots = vec![publish(storage, 5, 10)];
    for n in 0..living {
        publish(storage, 10 + n, 100);
    }
    ticks(storage, &[Some(3)]);
    for slot in [early[0], early[2]] {
        assert_eq!(removed(&expire(storage)), Some(slot), "premise");
        drain(storage);
    }
    slots.push(publish(storage, 6, 10));
    slots.push(publish(storage, 7, 10));
    ticks(storage, &[Some(4)]);
    assert_eq!(removed(&expire(storage)), Some(early[1]), "premise");
    drain(storage);
    slots.push(publish(storage, 8, 10));
    assert_eq!(
        (slots[1], slots[3], slots[2]),
        (early[0], early[1], early[2]),
        "premise: the returned slots are taken again, the lowest first"
    );
    slots
}

/// The oldest member lives, and one living member stands between the first
/// and the second expired member. The expired leave in the order of their
/// publications: each step reads the oldest member and scans from the hand,
/// the second step past the living member. A step that leaves the choice
/// behind a living oldest member to the slot walk takes the third expired
/// member first, whose slot the cursor rests on.
#[test]
fn behind_a_living_oldest_member_the_expired_leave_in_queue_order_from_the_hand() {
    let storage = joining(6);
    let slots = behind_a_living_oldest(&storage, 1);
    ticks(&storage, &[Some(10)]);
    let mut left = Vec::new();
    let mut visits = Vec::new();
    for _ in 0..slots.len() {
        let report = expire(&storage);
        visits.push(report.visited);
        left.push(removed(&report).expect("an expired member"));
        drain(&storage);
    }
    assert_eq!(left, slots);
    assert_eq!(visits, [2, 3, 2, 2]);
    assert_eq!(removed(&expire(&storage)), None);
    let mut reader = storage.register().unwrap();
    for n in [1, 10] {
        drop(lookup(&mut reader, &key(n), RETRIES).expect("a living member is served"));
    }
}

/// Nine living members stand between the first and the second expired
/// member, one more than a scan from the hand reads. The second step's scan
/// names none and the slot walk takes the member at its cursor, the third
/// expired one; the hand then rests on the fourth, which leaves next, and
/// the last step finds no hand behind the queue's newest member and walks to
/// the second. A scan from the hand with no bound takes the four in the
/// order of their publications.
#[test]
fn a_scan_from_the_hand_reads_eight_members_and_leaves_the_rest_to_the_slot_walk() {
    let storage = joining(14);
    let slots = behind_a_living_oldest(&storage, 9);
    ticks(&storage, &[Some(10)]);
    let mut left = Vec::new();
    for _ in 0..slots.len() {
        left.push(removed(&expire(&storage)).expect("an expired member"));
        drain(&storage);
    }
    assert_eq!(left, [slots[0], slots[2], slots[3], slots[1]]);
    assert_eq!(removed(&expire(&storage)), None);
}

#[test]
fn a_scan_from_the_hand_passes_seven_living_members_and_names_the_expired_member_behind_them() {
    let storage = joining(12);
    let slots = behind_a_living_oldest(&storage, 7);
    ticks(&storage, &[Some(10)]);
    let mut left = Vec::new();
    for _ in 0..slots.len() {
        left.push(removed(&expire(&storage)).expect("an expired member"));
        drain(&storage);
    }
    assert_eq!(left, slots);
    assert_eq!(removed(&expire(&storage)), None);
}

/// The oldest member lives and the hand rests on the first of nine living
/// members. A step funded for three visits reads the oldest member and two
/// members from the hand, selects none, and charges
/// `SELECT_CONTROLS + 3 * SELECT_PER_VISIT`.
#[test]
fn a_step_funded_for_three_visits_reads_three_members_of_the_queue_and_no_slot_of_the_walk() {
    let storage = joined(14, true);
    let slots = behind_a_living_oldest(&storage, 9);
    ticks(&storage, &[Some(10)]);
    assert_eq!(removed(&expire(&storage)), Some(slots[0]), "premise");
    drain(&storage);
    let cursor = in_flight_and_cursor(&storage).1;
    let allowance = SELECT_MIN + storage.commit_bundle() + 2 * SELECT_PER_VISIT;
    let mut spent = WorkBudget::new(allowance);
    let report = storage.expire_step(&mut spent).unwrap();
    assert_eq!((report.commit, report.visited), (None, 3), "{report:?}");
    assert!(report.budget_exhausted);
    assert_eq!(
        allowance - spent.remaining(),
        SELECT_CONTROLS + 3 * SELECT_PER_VISIT
    );
    assert_eq!(in_flight_and_cursor(&storage).1, cursor);
}

/// With either placement policy, all four residents have deadline
/// `u32::MAX`. A step one day later returns at the deadline bound: it reads
/// no member and debits nothing.
#[test]
fn a_step_on_a_table_whose_deadlines_all_lie_ahead_reads_no_member_and_debits_nothing() {
    for best_fit in [false, true] {
        let storage = joined(8, best_fit);
        for n in 1..=4 {
            publish(&storage, n, u64::from(u32::MAX));
        }
        ticks(&storage, &[Some(86_400)]);
        let mut spent = WorkBudget::new(1 << 16);
        let report = storage.expire_step(&mut spent).unwrap();
        let judged = ExpiryReport {
            sampled: Some(86_400_000_000_000),
            ..ExpiryReport::default()
        };
        assert_eq!(report, judged, "best fit {best_fit}");
        assert_eq!(spent.counters(), WorkBudget::new(0).counters());
    }
}
