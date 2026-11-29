//! A fill reservation takes the readiness word's refusal under the pool gate and writes
//! nothing.
//!
//! Each case builds a storage, moves its readiness word to one state and authority code with
//! admission left open, and calls the fill reservation once. The first test covers every word
//! that refuses: the reservation returns the word's refusal, takes the pool gate once, is
//! charged its gate try and no update, and leaves the ledger, every slot, the free-slot set and
//! the extent bitmap as they were. The second test publishes the authority's withdrawal between
//! the reservation's early cutoff read and its gate try, so only a word read after that step
//! can refuse. The third is the contrast: the same call on the words that admit a fill claims
//! one slot and one extent.

use std::sync::atomic::AtomicBool;

use super::boundary_tests::free_runs;
use super::readiness::{Event, State, Word};
use super::reserve::INTERPOSE_AFTER_OPEN_READ;
use super::reserve_tests::PAUSED;
use super::test_platform::TestPlatform;
use super::{ReserveError, SlotIndex, Storage, WorkBudget};
use crate::failover::serving::State as Authority;

/// Body bytes of the one reservation every case makes.
const BODY: usize = 100;
/// The lineage every publication of an authority carries.
const LINEAGE: u32 = 1;

/// Replay began over `rows` admitted bindings under the volume's own feed contract.
fn begin(rows: u64) -> Event {
    Event::BeginReplay {
        matches: true,
        rows,
    }
}

/// Applies `events` to `word` in order.
fn apply(word: &Word, events: &[Event]) {
    for &event in events {
        word.apply(event)
            .unwrap_or_else(|error| panic!("premise: the word takes {event:?}, not {error:?}"));
    }
}

/// A storage whose word took `events` and then, when one is given, the publication of `authority`.
fn storage_at(events: &[Event], authority: Option<Authority>) -> Storage<TestPlatform> {
    let storage = super::owner_fixture::storage(8);
    apply(&storage.readiness, events);
    if let Some(authority) = authority {
        storage.readiness.set_authority(authority, LINEAGE);
    }
    storage
}

/// The events that bring an attached volume's word to `Live` over no restored binding.
const TO_LIVE: [Event; 3] = [
    Event::Attach,
    Event::LoadComplete,
    Event::BeginReplay {
        matches: true,
        rows: 0,
    },
];

/// The ledger, every slot's state and incarnation, which slots the free-slot set holds, and the free
/// runs of the extent bitmap.
fn tables(storage: &Storage<TestPlatform>) -> impl PartialEq + std::fmt::Debug {
    let report = storage.pool_report().expect("premise: the pool reports");
    let count = report.descriptor.slot_count;
    let slots: Vec<_> = (0..count)
        .map(|slot| storage.slot_state(SlotIndex(slot)))
        .collect();
    let free_slots: Vec<bool> = {
        let mut access = storage
            .live_pool()
            .expect("premise: a live pool")
            .lock()
            .expect("premise: the pool gate is free");
        let mut tables = access.tables();
        let free = tables.free_slots();
        (0..count).map(|slot| free.contains(slot)).collect()
    };
    (
        report.ledger.expect("premise: the gate is not poisoned"),
        slots,
        free_slots,
        free_runs(storage),
    )
}

/// How many slots the free-slot set holds.
fn free_slot_count(storage: &Storage<TestPlatform>) -> usize {
    let count = storage
        .pool_report()
        .expect("premise: the pool reports")
        .descriptor
        .slot_count;
    let mut access = storage
        .live_pool()
        .expect("premise: a live pool")
        .lock()
        .expect("premise: the pool gate is free");
    let mut tables = access.tables();
    let free = tables.free_slots();
    (0..count).filter(|&slot| free.contains(slot)).count()
}

/// Units the free runs of the extent bitmap hold.
fn free_units(storage: &Storage<TestPlatform>) -> u64 {
    free_runs(storage).iter().map(|&(_, units)| units).sum()
}

/// One refused reservation on `storage`, whose word reads `state`: it returns `refusal` after one take of
/// the pool gate, charged that try and no update, and writes nothing.
fn refuses(name: &str, storage: &Storage<TestPlatform>, state: State, refusal: ReserveError) {
    assert_eq!(
        storage.readiness.state(),
        state,
        "premise: {name}: the word's readiness"
    );
    assert!(
        !storage.is_closed(),
        "premise: {name}: admission is open, so the cutoff refuses nothing"
    );
    let before = tables(storage);
    super::probe::arm();
    let mut budget = WorkBudget::new(1 << 20);
    let reserved = storage.reserve(Some(0), Some(BODY), &mut budget);
    assert_eq!(
        reserved.err(),
        Some(refusal),
        "{name}: the fill reservation returns the readiness word's refusal"
    );
    assert_eq!(
        super::probe::counts().gate_taken,
        1,
        "{name}: the refusal follows one take of the pool gate"
    );
    assert_eq!(
        tables(storage),
        before,
        "{name}: the refusal precedes every slot, free-set, extent and ledger write"
    );
    assert_eq!(
        (
            budget.counters().coordination_attempts,
            budget.counters().updates
        ),
        (1, 0),
        "{name}: the gate try is the only step the refused reservation is charged"
    );
    assert!(
        !storage.is_closed(),
        "{name}: the refusal leaves the admission cutoff open"
    );
}

/// One word that refuses: its name, the events that move the word there, the authority code set
/// on it, the state it then holds and the refusal the reservation returns.
type Refusing<'a> = (&'a str, &'a [Event], Option<Authority>, State, ReserveError);

/// With admission open, a fill reservation refuses by the readiness word alone: `Bootstrapping` at
/// `Detached` once an attach published an authority other than the withdrawal and at `Loading`,
/// `Loaded` and `Replaying`, `Closed` at `Withheld` and `Closed`, and `Withdrawn` at `Live` under the
/// withdrawn authority. Each refusal comes after the take of the pool gate and writes nothing.
#[test]
fn a_fill_reservation_takes_each_refusal_of_the_readiness_word_under_the_gate_and_writes_nothing() {
    use ReserveError::{Bootstrapping, Closed, Withdrawn};
    let attach = [Event::Attach];
    let load = [Event::Attach, Event::LoadComplete];
    let replay = [Event::Attach, Event::LoadComplete, begin(1)];
    let withheld = [TO_LIVE[0], TO_LIVE[1], TO_LIVE[2], Event::Withdraw];
    let closed = [TO_LIVE[0], TO_LIVE[1], TO_LIVE[2], Event::Close];
    let cases: [Refusing<'_>; 13] = [
        (
            "Detached under PreBoundary",
            &[],
            Some(Authority::PreBoundary),
            State::Detached,
            Bootstrapping,
        ),
        (
            "Detached under Serving",
            &[],
            Some(Authority::Serving),
            State::Detached,
            Bootstrapping,
        ),
        (
            "Detached under Recovering",
            &[],
            Some(Authority::Recovering),
            State::Detached,
            Bootstrapping,
        ),
        (
            "Detached under a closed authority",
            &[],
            Some(Authority::Closed),
            State::Detached,
            Bootstrapping,
        ),
        ("Loading", &attach, None, State::Loading, Bootstrapping),
        ("Loaded", &load, None, State::Loaded, Bootstrapping),
        ("Replaying", &replay, None, State::Replaying, Bootstrapping),
        (
            "Loading under Serving",
            &attach,
            Some(Authority::Serving),
            State::Loading,
            Bootstrapping,
        ),
        (
            "Replaying under Serving",
            &replay,
            Some(Authority::Serving),
            State::Replaying,
            Bootstrapping,
        ),
        ("Withheld", &withheld, None, State::Withheld, Closed),
        (
            "Withheld under Serving",
            &withheld,
            Some(Authority::Serving),
            State::Withheld,
            Closed,
        ),
        ("Closed", &closed, None, State::Closed, Closed),
        (
            "Live under Withdrawn",
            &TO_LIVE,
            Some(Authority::Withdrawn),
            State::Live,
            Withdrawn,
        ),
    ];
    for (name, events, authority, state, refusal) in cases {
        let storage = storage_at(events, authority);
        refuses(name, &storage, state, refusal);
    }
}

/// Publishes the authority's withdrawal on the paused storage, leaving its readiness at `Live` and its
/// admission cutoff open, and zeroes the probe's counts for the steps that follow.
fn withdraw_authority(cutoff: &AtomicBool) {
    let storage = PAUSED.take().expect("premise: a test planted its storage");
    assert!(
        !cutoff.load(std::sync::atomic::Ordering::SeqCst),
        "premise: the reservation read the cutoff open"
    );
    storage
        .readiness
        .set_authority(Authority::Withdrawn, LINEAGE);
    super::probe::arm();
}

/// The authority's withdrawal published after the reservation's early cutoff read and before its gate
/// try leaves the cutoff open and the readiness at `Live`, so the word read after that step is the one
/// check that refuses: the reservation takes the pool gate once, refuses `Withdrawn`, and writes nothing.
#[test]
fn an_authority_withdrawn_between_the_open_read_and_the_gate_try_refuses_the_reservation() {
    let storage: &'static Storage<TestPlatform> =
        Box::leak(Box::new(storage_at(&TO_LIVE, Some(Authority::Serving))));
    assert_eq!(
        storage.readiness.state(),
        State::Live,
        "premise: the word reads Live under Serving"
    );
    let before = tables(storage);

    PAUSED.set(Some(storage));
    INTERPOSE_AFTER_OPEN_READ.with(|hook| hook.set(Some(withdraw_authority)));
    let mut budget = WorkBudget::new(1 << 20);
    let reserved = storage.reserve(Some(0), Some(BODY), &mut budget);
    assert!(
        INTERPOSE_AFTER_OPEN_READ.with(|hook| hook.get().is_none()) && PAUSED.get().is_none(),
        "premise: the withdrawal ran inside the reservation, after its open read"
    );
    assert!(
        storage.readiness.state() == State::Live && !storage.is_closed(),
        "premise: readiness stays Live and the cutoff open, so only the word's authority can refuse"
    );
    assert_eq!(
        reserved.err(),
        Some(ReserveError::Withdrawn),
        "the word read under the gate, after the withdrawal, refuses the reservation"
    );
    assert_eq!(
        super::probe::counts().gate_taken,
        1,
        "the refusal follows the take of the pool gate"
    );
    assert_eq!(
        tables(storage),
        before,
        "the refusal precedes every slot, free-set, extent and ledger write"
    );
    assert_eq!(
        (
            budget.counters().coordination_attempts,
            budget.counters().updates
        ),
        (1, 0),
        "the gate try is the only step the refused reservation is charged"
    );
}

/// The contrast: the same reservation on each word that admits a fill, an unattached storage, `Live`
/// before any authority is published and `Live` under `Serving`, takes the gate once, is charged the
/// try and the update, and claims one slot and at least one unit of the extent bitmap.
#[test]
fn the_same_reservation_on_a_word_that_admits_fills_claims_one_slot_and_an_extent() {
    let cases: [(&str, &[Event], Option<Authority>, State); 3] = [
        ("an unattached storage", &[], None, State::Detached),
        (
            "Live with no authority published",
            &TO_LIVE,
            None,
            State::Live,
        ),
        (
            "Live under Serving",
            &TO_LIVE,
            Some(Authority::Serving),
            State::Live,
        ),
    ];
    for (name, events, authority, state) in cases {
        let storage = storage_at(events, authority);
        assert_eq!(
            storage.readiness.state(),
            state,
            "premise: {name}: the word's readiness"
        );
        assert!(!storage.is_closed(), "premise: {name}: admission is open");
        let (slots, units) = (free_slot_count(&storage), free_units(&storage));
        super::probe::arm();
        let mut budget = WorkBudget::new(1 << 20);
        let reserved = storage.reserve(Some(0), Some(BODY), &mut budget);
        assert!(
            reserved.is_ok(),
            "{name}: the word admits the reservation, not {:?}",
            reserved.as_ref().err()
        );
        assert_eq!(
            super::probe::counts().gate_taken,
            1,
            "{name}: the reservation takes the pool gate once"
        );
        assert_eq!(
            (
                budget.counters().coordination_attempts,
                budget.counters().updates
            ),
            (1, 1),
            "{name}: an admitted reservation is charged its gate try and its update"
        );
        assert_eq!(
            free_slot_count(&storage),
            slots - 1,
            "{name}: an admitted reservation claims one slot"
        );
        assert!(
            free_units(&storage) < units,
            "{name}: an admitted reservation claims an extent"
        );
        drop(reserved);
    }
}
