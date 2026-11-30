//! Module invariant of storage/reserve.rs: the units of in-flight extents join
//! `free_units` when those extents return; until then they count toward maintenance's headroom target only.
//! So an evicted extent that a reader still pins funds no claim, and the claim succeeds only after the
//! extent returns.
//!
//! Every history builds an indexed heap storage of four units and eight slots with a clean reserve `R` of
//! one unit, and publishes three one-unit objects, which leaves the free units at `R`. One removal step then
//! evicts an object, and certification and service run once.
//!
//! - Fault, `an_evicted_extent_a_reader_pins_funds_no_claim_until_it_returns`: a registered reader entered
//!   its protected section before the eviction. The domain report shows `free_units == R` and
//!   `in_flight_units == 1`. A one-unit `Storage::reserve` must refuse `CleanReserve` and change nothing a
//!   claim could write: the pool state, the raw ledger, the free runs and every slot word, read while the
//!   claim's result is still held. The reader then leaves, certification and service return the extent
//!   (`in_flight_units == 0`, `free_units == R + 1`), the same claim succeeds and leaves `R` free, service
//!   credits nothing more and the next claim refuses `CleanReserve` again.
//! - Control, `an_evicted_extent_no_reader_pins_returns_and_funds_one_claim`: the same steps with no reader
//!   in a protected section. The first round of certification and service returns the extent, the claim
//!   succeeds at once and the next one refuses.
//!
//! Each history records what it sees into a value. The steps after the first claim run under
//! `catch_unwind`, and every reservation and the reader are dropped before an assertion runs, so a failure
//! ends in the test's own result line.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::budget::WorkBudget;
use super::clean_reserve_tests::storage_reserving;
use super::extent::RawPartition;
use super::owner::Storage;
use super::publish_tests::key;
use super::reserve::ReserveError;
use super::tables::PoolState;
use super::test_platform::TestPlatform;

const SLOTS: usize = 8;
/// Units in the volume.
const UNITS: usize = 4;
/// The clean reserve `R`, in units.
const RESERVE: u64 = 1;
/// Rounds of certification and service the evicted extent gets to return in.
const ROUNDS: usize = 8;

/// An indexed storage of [`UNITS`] units and eight slots with a clean reserve of [`RESERVE`] units,
/// admitting bodies up to one unit, with headroom watermarks so the domain report is available.
fn storage() -> Storage<TestPlatform> {
    storage_reserving(UNITS, RESERVE)
}

fn budget() -> WorkBudget {
    WorkBudget::new(1 << 12)
}

/// Every word a claim could write, read under the pool gate: the pool state with the slot ledger and the
/// claim cursor, the raw ledger, the free runs of the extent bitmap, and every slot's word.
#[derive(Debug, PartialEq)]
struct Snapshot {
    state: PoolState,
    raw: RawPartition,
    free_runs: Vec<(u64, u64)>,
    words: Vec<u64>,
}

fn snapshot(storage: &Storage<TestPlatform>) -> Snapshot {
    let live = storage.live_pool().expect("a live pool");
    let mut access = live.lock().expect("the pool gate");
    let mut tables = access.tables();
    let state = *tables.state;
    let extents = tables.extents();
    let (raw, free_runs) = (extents.ledger(), extents.free_set());
    drop(access);
    let words = (0..SLOTS).map(|slot| live.word(slot)).collect();
    Snapshot {
        state,
        raw,
        free_runs,
        words,
    }
}

/// The domain report's `(free_units, in_flight_units)`.
fn units(storage: &Storage<TestPlatform>) -> (u64, u64) {
    let domain = storage.domain_report().expect("a domain report");
    (domain.free_units, domain.in_flight_units)
}

/// One round of certification, then service; returns the slots service serviced.
fn round(storage: &Storage<TestPlatform>) -> usize {
    let _ = storage.certify(&mut budget()).expect("certification");
    storage.service(&mut budget()).expect("service").serviced
}

/// A one-unit claim's outcome with the reservation dropped.
fn outcome<T>(claim: &Result<T, ReserveError>) -> Result<(), ReserveError> {
    claim.as_ref().map(|_| ()).map_err(|&error| error)
}

/// What the steps after the first claim showed.
#[derive(Debug)]
struct Later {
    /// Whether the evicted extent returned within [`ROUNDS`] rounds.
    returned: bool,
    /// `(free_units, in_flight_units)` once it returned.
    after_return: (u64, u64),
    /// The one-unit claim made then.
    claim: Result<(), ReserveError>,
    /// Slots the round after that claim serviced, and the free units it left.
    serviced: usize,
    free_after_claim: u64,
    /// The one-unit claim made while the first is held.
    next: Result<(), ReserveError>,
}

/// What one history showed.
#[derive(Debug)]
struct Seen {
    /// The free units after the three publications.
    free_after_publishing: u64,
    /// Whether the removal step committed an eviction.
    evicted: bool,
    /// `(free_units, in_flight_units)` after the eviction and one round.
    after_eviction: (u64, u64),
    /// The one-unit claim made then, and the snapshots around it.
    first: Result<(), ReserveError>,
    before: Snapshot,
    after: Snapshot,
    /// The later steps, or the message of a panic among them.
    later: Result<Later, String>,
}

/// Publishes three one-unit objects, evicts one with a reader in its protected section when `pinned`, runs
/// one round, makes a one-unit claim, lets the reader go, waits for the extent's return and claims twice.
fn history(pinned: bool) -> Seen {
    let storage = storage();
    for n in 1..=3 {
        super::lookup_tests::publish(&storage, key(n), u64::MAX, &[n; 20]);
    }
    let free_after_publishing = units(&storage).0;
    let mut reader = storage.register().expect("a reader registers");
    let protected = pinned.then(|| reader.enter().expect("the reader enters"));
    let report = storage
        .evict_step(&mut budget(), |_, _| true)
        .expect("the removal step ran");
    let evicted = report.commit.is_some();
    let _ = round(&storage);
    let after_eviction = units(&storage);

    let before = snapshot(&storage);
    let claim = storage.reserve(Some(1), Some(1), &mut budget());
    let after = snapshot(&storage);
    let first = outcome(&claim);

    let later = catch_unwind(AssertUnwindSafe(|| {
        drop(protected);
        let mut rounds = 0;
        while units(&storage).1 != 0 && rounds < ROUNDS {
            let _ = round(&storage);
            rounds += 1;
        }
        let after_return = units(&storage);
        // On the pinned history the first claim was refused and holds nothing; on the control it is the claim
        // the returned extent funds.
        let held = match claim {
            Ok(held) => Ok(held),
            Err(_) => storage.reserve(Some(1), Some(1), &mut budget()),
        };
        let serviced = round(&storage);
        let free_after_claim = units(&storage).0;
        let next = storage.reserve(Some(1), Some(1), &mut budget());
        let seen = Later {
            returned: after_return.1 == 0,
            after_return,
            claim: outcome(&held),
            serviced,
            free_after_claim,
            next: outcome(&next),
        };
        drop((next, held));
        seen
    }))
    .map_err(|panic| {
        panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
            .unwrap_or_else(|| "a panic without a message".to_owned())
    });
    drop(reader);
    Seen {
        free_after_publishing,
        evicted,
        after_eviction,
        first,
        before,
        after,
        later,
    }
}

#[test]
fn an_evicted_extent_a_reader_pins_funds_no_claim_until_it_returns() {
    let seen = history(true);
    assert_eq!(
        seen.free_after_publishing, RESERVE,
        "premise: three one-unit objects leave the free units at the clean reserve"
    );
    assert!(seen.evicted, "premise: the removal step evicted an object");
    assert_eq!(
        seen.after_eviction,
        (RESERVE, 1),
        "premise: the evicted extent is in flight under the pinned reader and the free units stay at R"
    );
    assert_eq!(
        seen.first,
        Err(ReserveError::CleanReserve),
        "the units of an in-flight extent fund no claim"
    );
    assert_eq!(
        seen.after, seen.before,
        "the refused claim changed no ledger, slot or free run"
    );
    let later = seen.later.expect("the steps after the refused claim ran");
    assert!(
        later.returned,
        "the evicted extent returned once the reader left: {later:?}"
    );
    assert_eq!(
        later.after_return,
        (RESERVE + 1, 0),
        "the in-flight extent's unit joined the free units when it returned"
    );
    assert_eq!(
        later.claim,
        Ok(()),
        "the same claim succeeds after the extent returned"
    );
    assert_eq!(
        (later.serviced, later.free_after_claim),
        (0, RESERVE),
        "the claim left the clean reserve and further service credits nothing"
    );
    assert_eq!(
        later.next,
        Err(ReserveError::CleanReserve),
        "the next claim refuses again"
    );
}

#[test]
fn an_evicted_extent_no_reader_pins_returns_and_funds_one_claim() {
    let seen = history(false);
    assert_eq!(
        seen.free_after_publishing, RESERVE,
        "premise: three one-unit objects leave the free units at the clean reserve"
    );
    assert!(seen.evicted, "premise: the removal step evicted an object");
    assert_eq!(
        seen.after_eviction,
        (RESERVE + 1, 0),
        "with no pinned reader the first round returns the evicted extent"
    );
    assert_eq!(
        seen.first,
        Ok(()),
        "the returned extent funds a one-unit claim"
    );
    assert_ne!(
        seen.after, seen.before,
        "the claim took its unit and its slot"
    );
    let later = seen.later.expect("the steps after the claim ran");
    assert_eq!(
        (later.after_return, later.claim),
        ((RESERVE, 0), Ok(())),
        "the claim is held and left the clean reserve"
    );
    assert_eq!(
        (later.serviced, later.free_after_claim),
        (0, RESERVE),
        "further service credits nothing"
    );
    assert_eq!(
        later.next,
        Err(ReserveError::CleanReserve),
        "the next claim refuses on the clean reserve"
    );
}
