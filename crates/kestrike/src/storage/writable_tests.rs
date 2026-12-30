//! Tests derive expected state from protocol rules; byte checks read the simulated device and compare against records the test builds.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::cell::Cell;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::exact_child;

use super::admission::{Admitted, Decision};
use super::attempt_tests::{
    begin, departed, gate, invalidate, live, ready, records, revoked, service,
};
use super::budget::{BudgetDimension, BudgetShort, WorkBudget};
use super::claim_exit_tests::{
    FREE, PARKED, PARKED_RESIDENT, RETIRED, conserved_after_service, conserved_at,
};
use super::claims_ahead::{AHEAD, ClaimsAhead};
use super::config::StorageConfig;
use super::device::sim::{Event, Fault, QuiesceMode, SimControl, Unwind};
use super::device::{
    CommandToken, DeviceStatus, IO_UNIT, Operation, RefusalReason, SMALL_EXTENT, SubmitRefusal,
};
use super::extent::ExtentLocator;
use super::fill::Record;
use super::finalize::{Blockers, Finalization, FinalizeError};
use super::layout::{LayoutError, ObjectGeometry};
use super::ledger::SlotPartition;
use super::lookup_tests::lookup;
use super::owner::{Pool, Storage};
use super::owner_fixture::{write_holds, write_tokens};
use super::placed_claim_hint_tests::{Hinted, logged};
use super::prefetch::{RMW_WAITS_FOR_HINTS, WRITE_HINTS};
use super::probe;
use super::publish_tests::{
    PAGE, RETRIES, TRIES, budget, candidates, index_config, key, report, storage_config,
    storage_from,
};
use super::record::{
    Crc32c, ExpectedHeader, ExtentPosition, RecordIdentity, header_bytes, verify_header,
};
use super::reserve::INTERPOSE_AFTER_OPEN_READ;
use super::seeded::SplitMix64;
use super::tables::{SlotIndex, SlotState};
use super::test_platform::{TestPlatform, blocked, finalize};
use super::volume_fixture::{
    BUFFER, Device, SESSION, ample_io, arena, arena_classed, arena_with, attach_with, extent,
    place, record_bytes, settle, step,
};
use super::word::ABANDONED;
use super::writable::INTERPOSE_BEFORE_REVALIDATION;
use super::{
    ExtentReservation, FillPublishError, FillReserveError, Part, ReceiveError, ReserveError,
    WritableFill,
};
use crate::index::{IndexConfig, Key};
use crate::sim::round::turn_until;

/// One reserved bit of a slot word. A word carrying it is malformed, so a
/// gate holder's read of it through `word::checked` panics under the gate.
pub(super) const RESERVED_BIT: u64 = 1 << 43;
const _: () = assert!(RESERVED_BIT & super::word::RESERVED == RESERVED_BIT);

/// Payload bytes of the (4, 20) objects most tests reserve.
const SMALL: usize = 24;
/// Visits the first extent reservation of a fixture's fresh volume makes:
/// the root summary, the one indexed run and the only chunk's bitmap word.
const WORK: usize = 3;

/// The extent work limit a reservation preflights on `storage`.
fn search(storage: &Storage<TestPlatform>) -> usize {
    storage.reserve_minimum() - 4
}
/// The record-aligned window length of every fixture.
const CHUNK: u64 = 8192;

pub(super) fn admit(storage: &Storage<TestPlatform>, metadata: usize, body: usize) -> Admitted {
    match storage.decide_admission(Some(metadata), Some(body)) {
        Decision::Admit(admitted) => admitted,
        other => panic!("expected Admit, got {other:?}"),
    }
}

/// Units `storage` charges an object of `metadata` and `body` bytes: every extent's local header and payload, in whole units.
pub(super) fn charge(storage: &Storage<TestPlatform>, metadata: usize, body: usize) -> u64 {
    ObjectGeometry::new((metadata + body) as u64, &storage.record)
        .expect("a payload within the object limit")
        .total_units()
}

pub(crate) fn reserve<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    key: &Key,
    metadata: usize,
    body: usize,
) -> Result<WritableFill<'s, 'a, TestPlatform>, FillReserveError> {
    reserve_at(
        storage,
        key,
        crate::storage::CacheVersion(0),
        metadata,
        body,
    )
}

pub(crate) fn reserve_at<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    key: &Key,
    version: crate::storage::CacheVersion,
    metadata: usize,
    body: usize,
) -> Result<WritableFill<'s, 'a, TestPlatform>, FillReserveError> {
    let attempt = storage
        .begin_fill(key, version, TRIES, &mut budget())
        .unwrap();
    let admitted = admit(storage, metadata, body);
    attempt.reserve_storage(admitted, Some(metadata), Some(body), TRIES, &mut budget())
}

/// [`reserve_at`] that returns `None` when the storage refuses the fill's begin or its reservation, dropping the
/// attempt, so a caller moves on or begins again later.
pub(crate) fn try_reserve_at<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    key: &Key,
    metadata: usize,
    body: usize,
) -> Option<WritableFill<'s, 'a, TestPlatform>> {
    try_reserve_version(
        storage,
        key,
        crate::storage::CacheVersion(0),
        metadata,
        body,
    )
}

pub(crate) fn try_reserve_version<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    key: &Key,
    version: crate::storage::CacheVersion,
    metadata: usize,
    body: usize,
) -> Option<WritableFill<'s, 'a, TestPlatform>> {
    let attempt = storage
        .begin_fill(key, version, TRIES, &mut budget())
        .ok()?;
    let admitted = admit(storage, metadata, body);
    (attempt.reserve_storage(admitted, Some(metadata), Some(body), TRIES, &mut budget())).ok()
}

pub(super) fn partition(storage: &Storage<TestPlatform>) -> (super::RawPartition, SlotPartition) {
    let ledger = storage.pool_report().unwrap().ledger.unwrap();
    (ledger.raw, ledger.slots)
}

fn slot_incarnation(storage: &Storage<TestPlatform>, slot: usize) -> u32 {
    storage.slot_state(SlotIndex(slot)).unwrap().1
}

fn drain_pool(storage: &Storage<TestPlatform>) {
    storage.service(&mut WorkBudget::new(1 << 10)).unwrap();
}

/// The slot the next claim for `k` takes: the lowest free slot of the key's
/// placement window, or the first free slot after it.
pub(super) fn next_slot(storage: &Storage<TestPlatform>, k: &Key) -> usize {
    let fingerprint = storage.route(k).unwrap().fingerprint();
    storage
        .live_pool()
        .unwrap()
        .claim_order(Some(fingerprint), 1)[0]
}

/// The slot the next claim for `k` takes, as [`next_slot`] predicts, and
/// the incarnation that claim installs on it.
pub(super) fn next_claim(storage: &Storage<TestPlatform>, k: &Key) -> (usize, u32) {
    let slot = next_slot(storage, k);
    (slot, slot_incarnation(storage, slot) + 1)
}

/// Asserts that the claim [`next_claim`] predicted ran and returned: its
/// slot's incarnation is the one the claim installed, the holdings pass the
/// conservation judge, and the slot is `Free`.
#[track_caller]
pub(super) fn returned_claim(storage: &Storage<TestPlatform>, (slot, claimed): (usize, u32)) {
    assert_eq!(
        slot_incarnation(storage, slot),
        claimed,
        "premise: the claim"
    );
    conserved_at(storage, slot, FREE);
}

/// Exhausts the incarnation of the first `count` slots a claim for `key(1)`
/// visits and returns the slot it then takes.
fn plant_exhausted(storage: &Storage<TestPlatform>, count: usize) -> usize {
    let fingerprint = storage.route(&key(1)).unwrap().fingerprint();
    let live_pool = storage.live_pool().unwrap();
    let order = live_pool.claim_order(Some(fingerprint), count + 1);
    let _held = live_pool.lock().unwrap();
    for &slot in &order[..count] {
        live_pool.set_incarnation(slot, u32::MAX);
    }
    order[count]
}

fn refused(
    storage: &Storage<TestPlatform>,
    lengths: (Option<usize>, Option<usize>),
    admitted: Admitted,
    budget: &mut WorkBudget,
    expected: FillReserveError,
) {
    let before = partition(storage);
    // The claims: the shard's additional-key count and the lease credits.
    let claims = |storage: &Storage<TestPlatform>| {
        let credits = storage.lease_report().unwrap().reserved;
        (super::publish_tests::report(storage, 0).reserved, credits)
    };
    let claimed = claims(storage);
    let head = next_slot(storage, &key(1));
    let attempt = begin(storage, &key(1)).unwrap();
    let serial = attempt.serial();
    let record = records(storage)
        .iter()
        .position(|record| *record == live(serial))
        .unwrap();
    let error = attempt
        .reserve_storage(admitted, lengths.0, lengths.1, TRIES, budget)
        .err();
    assert_eq!(error, Some(expected));
    conserved_at(storage, head, FREE);
    assert_eq!(records(storage)[record], departed(serial, false));
    assert_eq!(partition(storage), before);
    assert_eq!(claims(storage), claimed, "a refusal holds no claim");
    assert_eq!(service(storage).released, 1);
    assert_eq!(records(storage)[record], Record::Free);
}

#[test]
fn input_refusals_and_forged_decisions_consume_the_attempt_and_spend_nothing() {
    let storage = ready(4);
    let admitted = admit(&storage, 4, 20);
    let mut wider = storage_config(8);
    wider.volume.record.chunk_len *= 2;
    let wider = Storage::initialize(
        &wider.validate().unwrap(),
        &super::placement::PlacementConfig { control_home: 0 },
        TestPlatform::heap(super::publish_tests::PAGE),
    )
    .unwrap();
    let wider = admit(&wider, 4, 20);
    let mut zero = WorkBudget::new(0);
    type Lengths = (Option<usize>, Option<usize>);
    let cases: [(Lengths, Admitted, FillReserveError); 7] = [
        (
            (None, Some(20)),
            admitted,
            FillReserveError::Layout(LayoutError::UnknownLength),
        ),
        (
            (Some(4), None),
            admitted,
            FillReserveError::Layout(LayoutError::UnknownLength),
        ),
        (
            (Some(17), Some(20)),
            admitted,
            FillReserveError::Layout(LayoutError::MetadataTooLarge { len: 17, cap: 16 }),
        ),
        (
            (Some(4), Some(201)),
            admitted,
            FillReserveError::Layout(LayoutError::BodyTooLarge { len: 201, cap: 200 }),
        ),
        ((Some(4), Some(21)), admitted, FillReserveError::Superseded),
        (
            (Some(4), Some(20)),
            admit(&storage, 16, 100),
            FillReserveError::Superseded,
        ),
        ((Some(4), Some(20)), wider, FillReserveError::Superseded),
    ];
    for (lengths, forged, expected) in cases {
        refused(&storage, lengths, forged, &mut zero, expected);
    }
    assert_eq!(zero.counters(), super::WorkCounters::default());
}

/// The body of the two-extent object [`two_extents`] admits beside four metadata bytes.
const TWO_EXTENT_BODY: usize = super::geometry::EXTENT_PAYLOAD as usize + 1000;

/// A storage with one sequence arena root and one fill record whose caps admit [`TWO_EXTENT_BODY`], under a record format of `chunk_len`-byte windows.
fn two_extents(chunk_len: u32) -> Storage<TestPlatform> {
    let fills = [1];
    let index = crate::index::IndexConfig {
        fills: &fills,
        ..super::publish_tests::index_config(&[8], (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume(256 * crate::storage::IO_UNIT, 8);
    volume.block_roots = 1;
    volume.record.chunk_len = chunk_len;
    super::publish_tests::storage_from(
        &super::StorageConfig {
            body_cap: TWO_EXTENT_BODY,
            volume,
            ..super::publish_tests::storage_config(8)
        },
        &index,
        TestPlatform::heap(super::publish_tests::PAGE),
    )
}

/// Admission admits an object of two extents, and the fill reservation
/// claims its whole charge through a promise: the escrow holds none
/// of it once every extent is placed, and the abort returns every extent,
/// the block and the slot.
#[test]
fn a_multi_extent_object_is_reserved_through_a_promise_and_aborted_whole() {
    let body = TWO_EXTENT_BODY;
    let storage = two_extents(CHUNK as u32);
    let before = partition(&storage);
    let admitted = admit(&storage, 4, body);
    assert_eq!(admitted.extents(), 2);
    let fill = begin(&storage, &key(1))
        .unwrap()
        .reserve_storage(admitted, Some(4), Some(body), TRIES, &mut budget())
        .unwrap();
    let report = storage.pool_report().unwrap();
    assert_eq!(report.escrow_units, 0, "every extent placed");
    let held = before.0.free - report.ledger.unwrap().raw.free;
    assert_eq!(held as u64, charge(&storage, 4, body) * IO_UNIT as u64);
    fill.abort();
    assert_eq!(service(&storage).released, 1);
    assert_eq!(partition(&storage), before);
}

/// A decision's own lengths select the claim of one extent or the promise of
/// several, and each verifies the decision before it takes a gate: a
/// decision made for other lengths, of either extent count, or under another
/// record format refuses `Superseded`, leaves the escrow at zero and the
/// budget's counters at their defaults.
#[test]
fn a_forged_decision_for_a_multi_extent_object_is_superseded_on_either_path() {
    let body = TWO_EXTENT_BODY;
    let storage = two_extents(CHUNK as u32);
    let wider = two_extents(2 * CHUNK as u32);
    let two = admit(&storage, 4, body);
    let one = admit(&storage, 4, 20);
    assert_eq!((two.extents(), one.extents()), (2, 1));
    let mut zero = WorkBudget::new(0);
    for (lengths, forged) in [
        ((4, body), admit(&storage, 4, body - 1)),
        ((4, body), one),
        ((4, 20), two),
        ((4, body), admit(&wider, 4, body)),
    ] {
        refused(
            &storage,
            (Some(lengths.0), Some(lengths.1)),
            forged,
            &mut zero,
            FillReserveError::Superseded,
        );
        assert_eq!(storage.pool_report().unwrap().escrow_units, 0);
    }
    assert_eq!(zero.counters(), super::WorkCounters::default());
}

#[test]
fn every_budget_gate_and_capacity_refusal_consumes_the_attempt_and_returns_its_claims_once() {
    let storage = ready(4);
    let k = key(1);
    let before = partition(&storage);
    let admitted = admit(&storage, 4, 20);

    let mut whole = budget();
    let fill = begin(&storage, &k)
        .unwrap()
        .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut whole)
        .unwrap();
    let bundle = budget().remaining() - whole.remaining();
    let counters = whole.counters();
    // The pool and shard gate attempts and the one compare-exchange that
    // reserves both credits; the take; the slot, the record and the chain's
    // one bucket; the hash pass of the place's route.
    assert_eq!(counters.coordination_attempts, 3);
    assert_eq!(counters.updates, 1);
    assert_eq!(counters.visits, 3 + WORK);
    assert_eq!(counters.hashes, 1);
    assert_eq!(bundle, counters.comparisons + 3 + 1 + 3 + WORK + 1);
    fill.abort();
    assert_eq!(service(&storage).released, 1);
    // The extent search preflights its whole limit and the give-back,
    // then debits only its visits. The first funded budget is the spent
    // bundle less the search's visits and the six steps after the extent claim,
    // plus the limit and the give-back; every smaller budget refuses.
    for steps in 0..bundle + search(&storage) - WORK - 5 {
        let mut short = WorkBudget::new(steps);
        refused(
            &storage,
            (Some(4), Some(20)),
            admitted,
            &mut short,
            FillReserveError::BudgetExhausted,
        );
        assert_eq!(short.remaining(), 0, "budget of {steps}");
    }

    {
        let attempt = begin(&storage, &k).unwrap();
        let serial = attempt.serial();
        let held = storage.live_pool().unwrap().lock().unwrap();
        let mut spent = budget();
        assert_eq!(
            attempt
                .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut spent)
                .err(),
            Some(FillReserveError::Contended)
        );
        assert_eq!(spent.counters().coordination_attempts, 1);
        assert_eq!((spent.counters().visits, spent.counters().updates), (0, 0));
        drop(held);
        assert_eq!(partition(&storage), before);
        assert_eq!(records(&storage)[0], departed(serial, false));
        assert_eq!(service(&storage).released, 1);
    }
    {
        let attempt = begin(&storage, &k).unwrap();
        let serial = attempt.serial();
        let claim = next_claim(&storage, &k);
        let held = gate(&storage).lock().unwrap();
        let mut spent = budget();
        assert_eq!(
            attempt
                .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut spent)
                .err(),
            Some(FillReserveError::Contended)
        );
        returned_claim(&storage, claim);
        assert_eq!(spent.counters().coordination_attempts, 1 + TRIES);
        assert_eq!(partition(&storage), before);
        drop(held);
        assert_eq!(records(&storage)[0], departed(serial, false));
        assert_eq!(service(&storage).released, 1);
    }

    // Eight holders fill every slot and every unit but the one-unit clean
    // reserve, which the check under the gate refuses before the slot take.
    let holders: Vec<_> = (0..8)
        .map(|_| storage.reserve(Some(1), Some(1), &mut budget()).unwrap())
        .collect();
    let full = partition(&storage);
    {
        let attempt = begin(&storage, &k).unwrap();
        let serial = attempt.serial();
        let mut spent = budget();
        assert_eq!(
            attempt
                .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut spent)
                .err(),
            Some(FillReserveError::CleanReserve)
        );
        assert_eq!(spent.counters().visits, 0);
        assert_eq!(partition(&storage), full);
        assert_eq!(records(&storage)[0], departed(serial, false));
        assert_eq!(service(&storage).released, 1);
    }
    for holder in holders {
        storage
            .return_allocation(holder.release(), &mut budget())
            .unwrap();
    }
    assert_eq!(partition(&storage), before);

    let fills = [1];
    let index = crate::index::IndexConfig {
        fills: &fills,
        ..super::publish_tests::index_config(&[8], (1, 1), 1)
    };
    // Sixteen units for eight slots: with every slot held, a fill clears
    // the reserve and refuses `ObjectSlotsFull`.
    let roomy = super::publish_tests::storage_from(
        &super::StorageConfig {
            volume: crate::storage::test_volume(16 * crate::storage::IO_UNIT, 8),
            ..super::publish_tests::storage_config(8)
        },
        &index,
        TestPlatform::heap(super::publish_tests::PAGE),
    );
    roomy.platform.ticks(&[Some(1)]);
    let holders: Vec<_> = (0..8)
        .map(|_| roomy.reserve(Some(1), Some(1), &mut budget()).unwrap())
        .collect();
    let full = partition(&roomy);
    let attempt = begin(&roomy, &k).unwrap();
    let mut spent = budget();
    assert_eq!(
        attempt
            .reserve_storage(admit(&roomy, 4, 20), Some(4), Some(20), TRIES, &mut spent)
            .err(),
        Some(FillReserveError::ObjectSlotsFull)
    );
    assert_eq!(spent.counters().visits, 0);
    assert_eq!(partition(&roomy), full);
    drop(holders);

    // Five units for eight slots, holders at units 1 and 3: three free units
    // in separate runs clear the reserve for a two-unit layout, whose
    // extent claim refuses `PayloadFull` with slots to spare.
    let narrow = super::publish_tests::storage_from(
        &super::StorageConfig {
            body_cap: crate::storage::IO_UNIT,
            volume: crate::storage::test_volume(5 * crate::storage::IO_UNIT, 8),
            ..super::publish_tests::storage_config(8)
        },
        &index,
        TestPlatform::heap(super::publish_tests::PAGE),
    );
    let mut held: Vec<_> = (0..4)
        .map(|_| narrow.reserve(Some(1), Some(1), &mut budget()).unwrap())
        .collect();
    assert_eq!(held.remove(2).cancel(), Ok(()));
    assert_eq!(held.remove(0).cancel(), Ok(()));
    let drained = partition(&narrow);
    assert_eq!(drained.0.free, 3 * crate::storage::IO_UNIT);
    let large = admit(&narrow, 16, crate::storage::IO_UNIT);
    assert_eq!(charge(&narrow, 16, crate::storage::IO_UNIT), 2);
    let head = next_slot(&narrow, &key(1));
    // A refused claim restores the slot with its `Free` word, so its
    // incarnation does not move.
    let head_incarnation = slot_incarnation(&narrow, head);
    let mut spent = budget();
    refused(
        &narrow,
        (Some(16), Some(crate::storage::IO_UNIT)),
        large,
        &mut spent,
        FillReserveError::PayloadFull,
    );
    assert_eq!(slot_incarnation(&narrow, head), head_incarnation);
    assert_eq!(partition(&narrow), drained);

    let mut one_short = WorkBudget::new(1 + 1 + 1);
    refused(
        &narrow,
        (Some(16), Some(crate::storage::IO_UNIT)),
        large,
        &mut one_short,
        FillReserveError::BudgetExhausted,
    );
    assert_eq!(one_short.remaining(), 0);
    assert_eq!(one_short.counters().visits, 1);
    assert_eq!(slot_incarnation(&narrow, head), head_incarnation);
    assert_eq!(partition(&narrow), drained);

    let mut after_take = WorkBudget::new(1 + 1 + super::reserve::TAKE_BUNDLE);
    refused(
        &narrow,
        (Some(16), Some(crate::storage::IO_UNIT)),
        large,
        &mut after_take,
        FillReserveError::BudgetExhausted,
    );
    assert_eq!(after_take.remaining(), 0);
    assert_eq!(
        after_take.counters().visits,
        2,
        "premise: the refusal followed the take, whose visit and the give-back's are the two"
    );
    assert_eq!(slot_incarnation(&narrow, head), head_incarnation);
    assert_eq!(partition(&narrow), drained);
    drop(held);
}

/// A fill reservation that claimed its slot and extent and then finds its
/// shard gate poisoned refuses `Contended`, and one whose tries outlast its
/// budget at a busy shard gate refuses `BudgetExhausted`. The route's hash
/// and the slot's advanced incarnation show the refusal followed the claim.
/// Both refusals return the slot and the extent: the ledgers are as before,
/// the tables pass the conservation judge and the claimed slot is `Free`.
#[test]
fn a_fill_reservation_refused_at_its_shard_gate_returns_its_slot_and_extent() {
    let k = key(1);
    for poisoned in [true, false] {
        let storage = ready(2);
        let before = partition(&storage);
        let admitted = admit(&storage, 4, 20);
        let claim = next_claim(&storage, &k);
        let attempt = begin(&storage, &k).unwrap();
        let held = if poisoned {
            gate(&storage).try_lock().unwrap().poison();
            None
        } else {
            Some(gate(&storage).lock().unwrap())
        };
        let (tries, expected) = if poisoned {
            (TRIES, FillReserveError::Contended)
        } else {
            (usize::MAX, FillReserveError::BudgetExhausted)
        };
        let mut spent = budget();
        assert_eq!(
            attempt
                .reserve_storage(admitted, Some(4), Some(20), tries, &mut spent)
                .err(),
            Some(expected)
        );
        assert_eq!(spent.counters().hashes, 1, "premise: the route was hashed");
        returned_claim(&storage, claim);
        assert_eq!(partition(&storage), before);
        drop(held);
    }
}

thread_local! {
    /// Whether [`lose`] last raised the counter it moved.
    static RAISED: Cell<bool> = const { Cell::new(false) };
}

/// Moves `counter` one step off the value its next compare-exchange
/// expects, alternately up and down, and arms itself for the exchange after
/// that one, so every exchange of a bounded credit update on this thread
/// loses until [`stop_losing`] clears the hook.
fn lose(counter: &std::sync::atomic::AtomicUsize) {
    if RAISED.replace(!RAISED.get()) {
        counter.fetch_sub(1, Ordering::Relaxed);
    } else {
        counter.fetch_add(1, Ordering::Relaxed);
    }
    super::lease::INTERPOSE_BEFORE_CAS.with(|hook| hook.set(Some(lose)));
}

/// Clears [`lose`]'s hook and lowers `counter` again when its last move
/// raised it, so the counter holds the value no hook moved.
fn stop_losing(counter: &std::sync::atomic::AtomicUsize) {
    super::lease::INTERPOSE_BEFORE_CAS.with(|hook| hook.set(None));
    if RAISED.take() {
        counter.fetch_sub(1, Ordering::Relaxed);
    }
}

/// A fill reservation whose every credit exchange loses to another writer
/// until its budget runs out refuses `Contended` after its slot and extent
/// claim, holding no credit, and returns the slot and the extent: the tables
/// pass the conservation judge and the claimed slot is `Free`.
#[test]
fn a_fill_reservation_whose_credit_exchanges_all_lose_returns_its_slot_and_extent() {
    let storage = ready(2);
    let before = partition(&storage);
    let k = key(1);
    let admitted = admit(&storage, 4, 20);
    let claim = next_claim(&storage, &k);
    let attempt = begin(&storage, &k).unwrap();
    INTERPOSE_BEFORE_REVALIDATION.with(|hook| {
        hook.set(Some(|_| {
            super::lease::INTERPOSE_BEFORE_CAS.with(|hook| hook.set(Some(lose)));
        }));
    });
    let mut spent = budget();
    let refused = attempt
        .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut spent)
        .err();
    stop_losing(&storage.leases().reserved);
    assert_eq!(refused, Some(FillReserveError::Contended));
    assert_eq!(spent.remaining(), 0);
    let leases = storage.lease_report().unwrap();
    assert!(leases.cas_failed > 1, "{leases:?}");
    assert_eq!(leases.reserved, 0, "the refusal holds no credit");
    returned_claim(&storage, claim);
    assert_eq!(partition(&storage), before);
}

/// An odd sequence on the shard, which only a writer inside its bracket
/// leaves, is a malformed table under the shard gate: a fill reservation that
/// claimed its slot and extent refuses `Corrupt` at its place claim and
/// poisons the shard gate. The refusal returns the slot and the extent: the
/// tables pass the conservation judge and the claimed slot is `Free`.
#[test]
fn a_fill_reservation_over_an_odd_shard_sequence_refuses_corrupt_and_returns_its_slot() {
    let storage = ready(2);
    let before = partition(&storage);
    let k = key(1);
    let admitted = admit(&storage, 4, 20);
    let claim = next_claim(&storage, &k);
    let attempt = begin(&storage, &k).unwrap();
    let sequence = &super::attempt_tests::shard_control(&storage).sequence;
    sequence.store(sequence.load(Ordering::SeqCst) | 1, Ordering::SeqCst);
    assert_eq!(
        attempt
            .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget())
            .err(),
        Some(FillReserveError::Corrupt)
    );
    assert!(gate(&storage).is_poisoned());
    returned_claim(&storage, claim);
    assert_eq!(partition(&storage), before);
}

#[test]
fn a_newer_attempt_on_the_same_key_survives_the_older_ones_refusal() {
    let storage = ready(3);
    let k = key(1);
    let before = partition(&storage);

    let first = begin(&storage, &k).unwrap();
    assert_eq!(first.serial(), 1);
    assert_eq!(invalidate(&storage, &k).unwrap().revoked, Some(1));
    let second = begin(&storage, &k).unwrap();
    assert_eq!(second.serial(), 2);
    assert_eq!(records(&storage), [revoked(1), live(2), Record::Free]);

    let admitted = admit(&storage, 4, 20);
    let claim = next_claim(&storage, &k);
    assert_eq!(
        first
            .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget())
            .err(),
        Some(FillReserveError::Superseded)
    );
    returned_claim(&storage, claim);
    assert_eq!(partition(&storage), before);
    assert_eq!(
        records(&storage),
        [departed(1, true), live(2), Record::Free]
    );

    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let mut fill = second
        .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget())
        .unwrap();
    assert_eq!(fill.serial(), 2);
    assert_eq!(
        fill.receive(&mut dev.volume, &[7; 20], &mut ample_io()),
        Ok(20)
    );
    assert_eq!(
        records(&storage),
        [departed(1, true), live(2), Record::Free]
    );
    fill.abort();
    assert_eq!(
        records(&storage),
        [departed(1, true), departed(2, false), Record::Free]
    );
    // Nothing was submitted, so the abort returned the extent at once.
    assert_eq!(service(&storage).released, 2);
    assert_eq!(partition(&storage), before);
}

/// A count planted on the claimed slot after its claim makes the refused
/// reservation's rollback refuse: the slot is abandoned in place with its
/// right still counted, the gate stays usable, and finalization blocks on
/// the held slot instead of poisoning.
#[test]
fn a_refused_attempts_reservation_abandons_a_slot_that_counts_a_right() {
    let mut storage = ready(2);
    let k = key(1);
    let attempt = begin(&storage, &k).unwrap();
    assert_eq!(invalidate(&storage, &k).unwrap().revoked, Some(1));
    let admitted = admit(&storage, 4, 20);
    let head = next_slot(&storage, &k);
    let live_pool = storage.live_pool().unwrap();
    // The claimed slot's count is zero, so `REF` gives it a count of one.
    plant_before_revalidation(live_pool, head, super::word::REF);
    let refused = attempt
        .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget())
        .err();
    assert_eq!(refused, Some(FillReserveError::Superseded));
    assert_eq!(records(&storage), [departed(1, true), Record::Free]);
    assert!(live_pool.try_lock_quiet().is_ok());
    assert_eq!(refs(&storage, head), 1);
    assert_ne!(live_pool.flags(head) & ABANDONED, 0);
    assert_eq!(service(&storage).released, 1);
    assert!(matches!(
        finalize(&mut storage),
        Ok(Finalization::Blocked(_))
    ));
    assert_eq!(records(&storage), [Record::Free, Record::Free]);
}

/// A reserved bit planted on the claimed slot makes the refused
/// reservation's rollback panic under the pool gate: the record stays
/// occupied, the gate stays poisoned, and finalization returns `Poisoned`.
#[test]
fn a_panicking_rollback_keeps_the_refused_attempts_record_occupied() {
    let mut storage = ready(2);
    let k = key(1);
    let attempt = begin(&storage, &k).unwrap();
    assert_eq!(invalidate(&storage, &k).unwrap().revoked, Some(1));
    let admitted = admit(&storage, 4, 20);
    let head = next_slot(&storage, &k);
    let live_pool = storage.live_pool().unwrap();
    plant_before_revalidation(live_pool, head, RESERVED_BIT);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        attempt.reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget())
    }));
    assert!(outcome.is_err());
    drop(outcome);
    assert_eq!(records(&storage), [revoked(1), Record::Free]);
    assert!(live_pool.try_lock_quiet().is_err());
    assert_eq!(service(&storage).released, 0);
    assert_eq!(finalize(&mut storage), Err(FinalizeError::Poisoned));
    assert_eq!(records(&storage), [revoked(1), Record::Free]);
}

/// A reserved bit planted on the slot the claim takes next makes the
/// reservation's extent claim panic under the pool gate: the record stays
/// occupied, the gate stays poisoned, service releases nothing, and
/// finalization returns `Poisoned`.
#[test]
fn a_panicking_claim_keeps_the_attempts_record_occupied() {
    let mut storage = ready(2);
    let k = key(1);
    let attempt = begin(&storage, &k).unwrap();
    let admitted = admit(&storage, 4, 20);
    let head = next_slot(&storage, &k);
    let live_pool = storage.live_pool().unwrap();
    live_pool.edit_word(head, |word| word | RESERVED_BIT);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        attempt.reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget())
    }));
    assert!(outcome.is_err());
    drop(outcome);
    assert!(live_pool.try_lock_quiet().is_err());
    assert_eq!(records(&storage), [live(1), Record::Free]);
    assert_eq!(service(&storage).released, 0);
    assert_eq!(finalize(&mut storage), Err(FinalizeError::Poisoned));
    assert_eq!(records(&storage), [live(1), Record::Free]);
}

/// The hook runs once after the next reservation claims `head` and before
/// its record's revalidation, oring `bits` into `head`'s word.
fn plant_before_revalidation(live_pool: &Pool, head: usize, bits: u64) {
    thread_local! {
        static PLANTED: Cell<Option<(&'static std::sync::atomic::AtomicU64, u64)>> =
            const { Cell::new(None) };
    }
    // SAFETY: the word lives in the storage, which outlives the hook's one
    // run inside the reservation the caller makes next.
    let word: &'static std::sync::atomic::AtomicU64 =
        unsafe { &*std::ptr::from_ref(&live_pool.records()[head].ident) };
    PLANTED.with(|planted| planted.set(Some((word, bits))));
    INTERPOSE_BEFORE_REVALIDATION.with(|hook| {
        hook.set(Some(|_| {
            let (word, bits) = PLANTED.with(Cell::take).unwrap();
            word.fetch_or(bits, Ordering::Relaxed);
        }));
    });
}

#[test]
fn revocation_refuses_receives_and_keeps_the_owner_s_extent_and_record() {
    let storage = ready(2);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let k = key(1);
    let mut fill = reserve(&storage, &k, 4, 20).unwrap();
    assert_eq!(
        fill.receive(&mut dev.volume, &[1, 2], &mut ample_io()),
        Ok(2)
    );
    assert_eq!(invalidate(&storage, &k).unwrap().revoked, Some(1));
    assert_eq!(records(&storage), [revoked(1), Record::Free]);
    assert_eq!(
        fill.receive(&mut dev.volume, &[3, 4], &mut ample_io()),
        Err(ReceiveError::Revoked)
    );
    assert_eq!(fill.received(), 2);
    assert_eq!(partition(&storage).0.reserved, SMALL);
    let newer = begin(&storage, &k).unwrap();
    assert_eq!(newer.serial(), 2);
    fill.abort();
    assert_eq!(records(&storage), [departed(1, true), live(2)]);
    newer.abort();
}

#[test]
fn close_refuses_new_writes_and_every_reservation_cut_but_frees_nothing() {
    let storage = ready(3);
    let k = key(1);
    let before = partition(&storage);
    let admitted = admit(&storage, 4, 20);

    INTERPOSE_BEFORE_REVALIDATION.with(|hook| {
        hook.set(Some(|closed| {
            closed.store(true, Ordering::SeqCst);
        }));
    });
    let attempt = begin(&storage, &k).unwrap();
    let claim = next_claim(&storage, &k);
    assert_eq!(
        attempt
            .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget())
            .err(),
        Some(FillReserveError::Closed)
    );
    returned_claim(&storage, claim);
    assert!(storage.is_closed());
    assert_eq!(partition(&storage), before);
    assert_eq!(records(&storage)[0], departed(1, false));
    assert_eq!(service(&storage).released, 1);

    let storage = ready(3);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let mut open = reserve(&storage, &key(2), 4, 20).unwrap();
    assert_eq!(
        open.receive(&mut dev.volume, &[1, 2], &mut ample_io()),
        Ok(2)
    );
    let attempt = begin(&storage, &k).unwrap();
    storage.close();
    let mut zero = WorkBudget::new(0);
    assert_eq!(
        attempt
            .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut zero)
            .err(),
        Some(FillReserveError::Closed)
    );
    assert_eq!(zero.counters(), super::WorkCounters::default());
    assert_eq!(begin(&storage, &k).err(), Some(super::BeginError::Closed));

    assert_eq!(
        open.receive(&mut dev.volume, &[3], &mut ample_io()),
        Err(ReceiveError::Closed)
    );
    assert_eq!(
        open.receive(&mut dev.volume, &[], &mut ample_io()),
        Err(ReceiveError::Closed)
    );
    assert_eq!(open.received(), 2);
    assert_eq!(dev.volume.report().writes_submitted, 0);
    assert_eq!(partition(&storage).0.reserved, SMALL);
    // Nothing was submitted, so the abort returns the extent at once.
    open.abort();
    assert_eq!(
        (
            partition(&storage).0.reserved,
            partition(&storage).0.retired
        ),
        (0, 0)
    );
    assert_eq!(records(&storage)[0], departed(1, false));

    let storage = ready(3);
    let admitted = admit(&storage, 4, 20);
    let attempt = begin(&storage, &k).unwrap();
    INTERPOSE_AFTER_OPEN_READ.with(|hook| {
        hook.set(Some(|closed| {
            closed.store(true, Ordering::SeqCst);
        }));
    });
    let mut spent = budget();
    assert_eq!(
        attempt
            .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut spent)
            .err(),
        Some(FillReserveError::Closed)
    );
    assert_eq!((spent.counters().visits, spent.counters().updates), (0, 0));
    assert_eq!(partition(&storage), before);
    assert_eq!(records(&storage)[0], departed(1, false));

    let storage = ready(3);
    let admitted = admit(&storage, 4, 20);
    let attempt = begin(&storage, &k).unwrap();
    storage.close();
    assert_eq!(
        attempt
            .reserve_storage(admitted, None, Some(20), TRIES, &mut zero)
            .err(),
        Some(FillReserveError::Layout(LayoutError::UnknownLength))
    );

    // The volume's own close refuses receives with admission still open.
    let storage = ready(3);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let mut open = reserve(&storage, &key(2), 4, 20).unwrap();
    assert_eq!(
        open.receive(&mut dev.volume, &[1, 2], &mut ample_io()),
        Ok(2)
    );
    let _ = dev.volume.close();
    assert!(!storage.is_closed());
    assert_eq!(
        open.receive(&mut dev.volume, &[3], &mut ample_io()),
        Err(ReceiveError::Closed)
    );
    assert_eq!(open.received(), 2);
    open.abort();
}

/// A one-extent hold reads no readiness at the shard gate. Its claim read
/// `Live` under the pool gate; a withdrawal that lands after the claim and
/// before the revalidation leaves the reservation granted, its extent charged
/// and its record occupied, while a reservation of another key afterwards
/// refuses `Closed`.
#[test]
fn a_one_extent_hold_whose_claim_read_live_is_granted_across_a_withdrawal() {
    use super::readiness::State;
    thread_local! {
        static WITHDRAWS: Cell<Option<&'static Storage<TestPlatform>>> = const { Cell::new(None) };
    }
    let storage = ready(2);
    let buffers = arena();
    let dev = Device::new(&storage, &buffers);
    assert_eq!(dev.volume.readiness(), State::Live);
    // SAFETY: the storage outlives the hook's one run, inside the first
    // reservation below.
    let lent: &'static Storage<TestPlatform> = unsafe { &*std::ptr::from_ref(&storage) };
    WITHDRAWS.with(|cell| cell.set(Some(lent)));
    INTERPOSE_BEFORE_REVALIDATION.with(|hook| {
        hook.set(Some(|_| {
            let storage = WITHDRAWS.with(Cell::take).unwrap();
            assert_eq!(storage.withdraw(), State::Withheld);
        }));
    });
    let fill = reserve(&storage, &key(1), 4, 20)
        .expect("the revalidation of a one-extent claim reads no readiness");
    assert!(
        WITHDRAWS.with(Cell::take).is_none(),
        "the withdrawal ran between the claim and the revalidation"
    );
    assert_eq!(dev.volume.readiness(), State::Withheld);
    assert_eq!(partition(&storage).0.reserved, SMALL);
    assert_eq!(records(&storage)[0], live(1));
    assert_eq!(
        reserve(&storage, &key(2), 4, 20).err(),
        Some(FillReserveError::Closed)
    );
    fill.abort();
}

#[test]
fn abort_and_drop_dispose_of_the_block_before_the_record_departs() {
    let storage = ready(2);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let before = partition(&storage);

    let mut fill = reserve(&storage, &key(1), 4, 20).unwrap();
    let slot = fill.id().slot_index();
    let incarnation = slot_incarnation(&storage, slot);
    assert_eq!(fill.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
    fill.abort();
    conserved_at(&storage, slot, FREE);
    assert_eq!(partition(&storage), before);
    assert_eq!(
        storage.slot_state(SlotIndex(slot)),
        Some((SlotState::Free, incarnation))
    );
    assert_eq!(records(&storage), [departed(1, false), Record::Free]);
    conserved_after_service(&storage, slot, FREE);
    assert_eq!(service(&storage).released, 1);

    // A written record: the drop, and the abort whose rollback is refused,
    // abandon the extent to service.
    for (serial, abort) in [(2, false), (3, true)] {
        let mut fill = reserve(&storage, &key(1), 4, 20).unwrap();
        let slot = fill.id().slot_index();
        dev.fill(&mut fill, &[1; SMALL]);
        if abort {
            fill.abort();
        } else {
            drop(fill);
        }
        conserved_at(&storage, slot, RETIRED);
        assert_eq!(partition(&storage).0.retired, SMALL, "abort {abort}");
        assert_eq!(
            records(&storage),
            [departed(serial, false), Record::Free],
            "abort {abort}"
        );
        conserved_after_service(&storage, slot, FREE);
        assert_eq!(service(&storage).released, 1, "abort {abort}");
        assert_eq!(partition(&storage), before, "abort {abort}");
    }

    // With the pool gate busy, the drop and the abort park the slot.
    for (serial, abort) in [(4, false), (5, true)] {
        let fill = reserve(&storage, &key(1), 4, 20).unwrap();
        let slot = fill.id().slot_index();
        let held = storage.live_pool().unwrap().lock().unwrap();
        if abort {
            fill.abort();
        } else {
            drop(fill);
        }
        assert_eq!(
            records(&storage),
            [departed(serial, false), Record::Free],
            "abort {abort}"
        );
        drop(held);
        conserved_at(&storage, slot, PARKED);
        conserved_after_service(&storage, slot, FREE);
        assert_eq!(service(&storage).released, 1, "abort {abort}");
        assert_eq!(partition(&storage), before, "abort {abort}");
    }
}

/// A slot that counts a right at disposal is abandoned in place, by a drop
/// or an abort alike: the record departs, the slot keeps its right and its
/// abandonment flag, the gate stays usable, and finalization blocks on the
/// held slot instead of poisoning.
#[test]
fn a_disposal_of_a_fill_whose_slot_counts_a_right_abandons_in_place() {
    for drops in [false, true] {
        let mut storage = ready(2);
        let fill = reserve(&storage, &key(1), 4, 20).unwrap();
        let slot = fill.id().slot_index();
        let live_pool = storage.live_pool().unwrap();
        live_pool.set_refs(slot, 1);
        if drops {
            drop(fill);
        } else {
            fill.abort();
        }
        assert_eq!(
            records(&storage),
            [departed(1, false), Record::Free],
            "drops {drops}"
        );
        assert!(live_pool.try_lock_quiet().is_ok(), "drops {drops}");
        assert_eq!(refs(&storage, slot), 1, "drops {drops}");
        assert_ne!(live_pool.flags(slot) & ABANDONED, 0, "drops {drops}");
        assert_eq!(service(&storage).released, 1, "drops {drops}");
        assert!(
            matches!(finalize(&mut storage), Ok(Finalization::Blocked(_))),
            "drops {drops}"
        );
    }
}

/// A reserved bit planted on the fill's slot makes the reservation's
/// rollback panic under the pool gate, leaving the record occupied and the
/// gate poisoned; finalization returns `Poisoned`.
#[test]
fn a_panicking_disposal_keeps_the_record_occupied_and_blocks_finalization() {
    for drops in [false, true] {
        let mut storage = ready(2);
        let fill = reserve(&storage, &key(1), 4, 20).unwrap();
        let slot = fill.id().slot_index();
        let live_pool = storage.live_pool().unwrap();
        assert_eq!(
            records(&storage),
            [live(1), Record::Free],
            "drops {drops}: the reserved fill's record is occupied and undeparted"
        );
        assert_eq!(
            (
                live_pool.gate_state(slot).0,
                live_pool.flags(slot) & ABANDONED
            ),
            (SlotState::Filling, 0),
            "drops {drops}: the fill owns a filling slot that is not abandoned"
        );
        assert!(
            live_pool.try_lock_quiet().is_ok(),
            "drops {drops}: the pool gate is free before the disposal"
        );
        live_pool.edit_word(slot, |word| word | RESERVED_BIT);
        probe::arm();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if drops {
                drop(fill);
            } else {
                fill.abort();
            }
        }));
        assert!(outcome.is_err(), "drops {drops}");
        drop(outcome);
        assert_eq!(
            probe::events()
                .events
                .contains(&probe::Event::Parked { slot }),
            drops,
            "drops {drops}: only the drop's unwinding reservation parks"
        );
        assert_eq!(records(&storage), [live(1), Record::Free], "drops {drops}");
        assert!(live_pool.try_lock_quiet().is_err(), "drops {drops}");
        assert_eq!(live_pool.flags(slot) & ABANDONED, 0, "drops {drops}");
        assert_eq!(
            (
                live_pool.word(slot) & super::word::STATE,
                live_pool.word(slot) & RESERVED_BIT
            ),
            (SlotState::Filling.bits(), RESERVED_BIT),
            "drops {drops}: the slot is not returned and its word is as planted"
        );
        assert_eq!(
            finalize(&mut storage),
            Err(FinalizeError::Poisoned),
            "drops {drops}"
        );
        assert_eq!(records(&storage), [live(1), Record::Free], "drops {drops}");
    }
}

/// The same abort without the planted bit, on a fill no volume was offered: the abort returns, the record
/// departs, the reservation's extent and slot return, the gate stays free, and finalization is blocked
/// only by the departed record that fill service has not freed.
#[test]
fn an_abort_of_an_untouched_fill_departs_its_record_and_returns_its_extent() {
    let mut storage = ready(2);
    let before = partition(&storage);
    let fill = reserve(&storage, &key(1), 4, 20).unwrap();
    let slot = fill.id().slot_index();
    assert_ne!(
        partition(&storage),
        before,
        "the reservation holds an extent and a slot"
    );
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fill.abort()));
    assert!(outcome.is_ok(), "the abort of an untouched fill returns");
    assert_eq!(records(&storage), [departed(1, false), Record::Free]);
    let live_pool = storage.live_pool().unwrap();
    assert!(
        live_pool.try_lock_quiet().is_ok(),
        "the gate is free after a clean abort"
    );
    assert_eq!(
        partition(&storage),
        before,
        "the aborted fill's extent and slot return"
    );
    assert_eq!(
        (
            live_pool.word(slot) & super::word::STATE,
            live_pool.flags(slot) & ABANDONED
        ),
        (SlotState::Free.bits(), 0),
        "the slot is free and was never abandoned"
    );
    assert_eq!(
        finalize(&mut storage),
        Ok(Finalization::Blocked(Blockers {
            pending_fills: 1,
            ..Blockers::default()
        })),
        "only the departed record that fill service has not freed blocks finalization"
    );
}

#[test]
fn a_panic_in_the_revalidation_leaves_the_block_charged_and_the_record_occupied() {
    let mut storage = ready(2);
    let attempt = begin(&storage, &key(1)).unwrap();
    let admitted = admit(&storage, 4, 20);
    INTERPOSE_BEFORE_REVALIDATION
        .with(|hook| hook.set(Some(|_| panic!("unwind before the revalidation"))));
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        attempt.reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget())
    }));
    assert!(outcome.is_err());
    drop(outcome);
    assert_eq!(records(&storage), [live(1), Record::Free]);
    assert_eq!(partition(&storage).0.reserved, SMALL);
    let blockers = blocked(&mut storage);
    assert_eq!(blockers.fills, 1);
    assert_eq!(blockers.held_slots, 1);
}

#[test]
fn a_forgotten_fill_blocks_finalization_and_stays_charged() {
    let mut storage = ready(2);
    let fill = reserve(&storage, &key(1), 4, 20).unwrap();
    std::mem::forget(fill);
    assert_eq!(partition(&storage).0.reserved, SMALL);
    let blockers = blocked(&mut storage);
    assert_eq!(blockers.fills, 1);
    assert_eq!(blockers.held_slots, 1);
    assert_eq!(partition(&storage).0.reserved, SMALL);
}

fn observe_takes(
    storage: &Storage<TestPlatform>,
    admitted: Admitted,
    exhausted: usize,
    steps: usize,
) -> (Result<usize, FillReserveError>, usize) {
    let head = plant_exhausted(storage, exhausted);
    let head_incarnation = slot_incarnation(storage, head);
    let quarantined = partition(storage).1.quarantined;
    let attempt = begin(storage, &key(1)).unwrap();
    let mut spent = WorkBudget::new(steps);
    let outcome = attempt
        .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut spent)
        .map(|fill| {
            let slot = fill.id().slot_index();
            fill.abort();
            slot
        });
    let issued = usize::from(slot_incarnation(storage, head) > head_incarnation);
    let takes = partition(storage).1.quarantined - quarantined + issued;
    assert_eq!(service(storage).released, 1);
    drain_pool(storage);
    (outcome, takes)
}

#[test]
fn the_take_observer_equals_quarantine_delta_plus_the_issued_slot_at_every_budget() {
    let storage = ready(4);
    let admitted = admit(&storage, 4, 20);

    let head = plant_exhausted(&storage, 2);
    let head_incarnation = slot_incarnation(&storage, head);
    probe::arm();
    let mut whole = budget();
    let attempt = begin(&storage, &key(1)).unwrap();
    let after_begin = probe::counts();
    let fill = attempt
        .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut whole)
        .unwrap();
    assert_eq!(fill.id().slot_index(), head);
    assert_eq!(partition(&storage).1.quarantined, 2);
    assert_eq!(slot_incarnation(&storage, head), head_incarnation + 1);
    // The takes, the record and the chain's one bucket, whose walk notes
    // no record load.
    assert_eq!(whole.counters().visits, 3 + 1 + 1 + WORK);
    assert_eq!(probe::counts().loads - after_begin.loads, 3 + 1);
    let bundle = budget().remaining() - whole.remaining();
    fill.abort();
    assert_eq!(service(&storage).released, 1);
    // With one exhausted slot ahead, the first funded budget is the spent
    // bundle less one take, the search's visits and the six steps after
    // the extent claim, plus the limit and the give-back. One step less refuses at
    // the extent search's preflight, after the quarantine, and restores the
    // taken slot.
    let bundle_one = bundle - 6 + search(&storage) - WORK;

    for steps in [0, 1] {
        let (outcome, takes) = observe_takes(&storage, admitted, 1, steps);
        assert_eq!(outcome, Err(FillReserveError::BudgetExhausted));
        assert_eq!(takes, 0);
    }
    let (outcome, takes) = observe_takes(&storage, admitted, 1, bundle_one - 1);
    assert_eq!(outcome, Err(FillReserveError::BudgetExhausted));
    assert_eq!(takes, 1);
    for steps in [bundle_one, usize::MAX] {
        let (outcome, takes) = observe_takes(&storage, admitted, 1, steps);
        assert!(outcome.is_ok());
        assert_eq!(takes, 2);
    }
    // The two refusals before any take left their planted slot exhausted
    // and free; the three funded claims quarantined one slot each.
    assert_eq!(partition(&storage).1.quarantined, 2 + 3);
}

#[test]
fn the_submit_of_a_fill_s_first_segment_requests_the_lines_its_publication_stores() {
    let storage = ready(2);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let mut fill = reserve(&storage, &key(1), 4, 20).unwrap();
    let slot = fill.id().slot_index();
    let pool = storage.live_pool().unwrap();
    let ((), mut expected) = logged(|| {
        pool.prefetch_retirement(slot);
        pool.prefetch_slot(slot);
    });
    expected.sort_unstable();
    expected.dedup();
    assert_eq!(
        expected.len(),
        10,
        "premise: a publication requests eight naming lines, the record and the policy link of its slot"
    );
    let of_the_slot = |hinted: &[Hinted]| {
        let mut lines: Vec<_> = (hinted.iter().copied())
            .filter(|hint| expected.contains(hint))
            .collect();
        lines.sort_unstable();
        lines.dedup();
        lines
    };
    let (received, early) = logged(|| fill.receive(&mut dev.volume, &[7; 20], &mut ample_io()));
    assert_eq!(received, Ok(20));
    assert_eq!(
        fill.progress(&dev.volume).submitted_units,
        0,
        "premise: a record short of its last bytes has submitted no unit"
    );
    assert_eq!(
        of_the_slot(&early),
        Vec::new(),
        "a receive that submits no command requests none of the slot's lines"
    );
    let (received, hinted) = logged(|| fill.receive(&mut dev.volume, &[7; 4], &mut ample_io()));
    assert_eq!(received, Ok(4));
    let progress = fill.progress(&dev.volume);
    assert_eq!(
        progress.submitted_units, progress.len_units,
        "premise: the record's last bytes submit its first segment, and every unit is out"
    );
    assert_eq!(
        of_the_slot(&hinted),
        expected,
        "the submit of a fill's first segment requests the ten lines its publication stores, a device \
         write ahead of the bind; the wrong form leaves them to the publication's own start"
    );
    fill.abort();
}

#[test]
fn a_fill_hints_its_placement_window_and_its_bucket_before_revalidation() {
    const CLAIM_HINTS: usize = 4;
    const WINDOW_HINTS: usize = 5;
    const BUCKET_HINTS: usize = 3;
    thread_local! {
        static AT_REVALIDATION: Cell<usize> = const { Cell::new(0) };
    }
    fn arm() {
        INTERPOSE_BEFORE_REVALIDATION.with(|hook| {
            hook.set(Some(|_| {
                AT_REVALIDATION.with(|at| at.set(WRITE_HINTS.with(Cell::get)));
            }));
        });
    }
    let storage = ready(2);
    for (metadata, body) in [(4, 20), (16, 200)] {
        let before = WRITE_HINTS.with(Cell::get);
        arm();
        let fill = reserve(&storage, &key(1), metadata, body).unwrap();
        let before_revalidation = AT_REVALIDATION.with(Cell::get) - before;
        let hinted = WRITE_HINTS.with(Cell::get) - before;
        assert_eq!(
            before_revalidation,
            CLAIM_HINTS + BUCKET_HINTS + if RMW_WAITS_FOR_HINTS { 0 } else { WINDOW_HINTS }
        );
        assert_eq!(hinted, before_revalidation);
        fill.abort();
        assert_eq!(service(&storage).released, 1);
    }
    let fills = [2];
    let small = super::publish_tests::storage(
        3,
        &IndexConfig {
            fills: &fills,
            ..super::publish_tests::index_config(&[3], (1, 1), 1)
        },
    );
    let before = WRITE_HINTS.with(Cell::get);
    arm();
    let fill = reserve(&small, &key(1), 4, 20).unwrap();
    assert_eq!(AT_REVALIDATION.with(Cell::get) - before, BUCKET_HINTS);
    assert_eq!(WRITE_HINTS.with(Cell::get) - before, BUCKET_HINTS);
    fill.abort();
}

#[test]
fn reserve_receive_and_abort_allocate_nothing() {
    let storage = ready(2);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let k = key(1);
    let body = [3u8; 20];
    let allocations = crate::instrument::allocations();
    let attempt = begin(&storage, &k).unwrap();
    let admitted = admit(&storage, 4, 20);
    let mut fill = attempt
        .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget())
        .unwrap();
    assert_eq!(
        fill.receive(&mut dev.volume, &[1, 2, 3, 4], &mut ample_io()),
        Ok(4)
    );
    assert_eq!(
        fill.receive(&mut dev.volume, &body[..10], &mut ample_io()),
        Ok(10)
    );
    assert_eq!(
        fill.receive(&mut dev.volume, &[1; 11], &mut ample_io()),
        Err(ReceiveError::LengthExceeded)
    );
    assert_eq!(
        fill.receive(&mut dev.volume, &body[10..], &mut ample_io()),
        Ok(10)
    );
    fill.abort();
    assert_eq!(service(&storage).released, 1);
    let refused = begin(&storage, &k).unwrap();
    assert_eq!(
        refused
            .reserve_storage(admitted, Some(4), Some(21), TRIES, &mut budget())
            .err(),
        Some(FillReserveError::Superseded)
    );
    assert_eq!(crate::instrument::allocations(), allocations);
}

/// An indexed storage of eight slots whose objects hold up to three
/// receive-write buffers of body, over a 128-unit volume, with `fills` fill
/// records and `object_rights` rights per object.
pub(super) fn wide(fills: usize, object_rights: usize) -> Storage<TestPlatform> {
    wide_over(fills, object_rights, 128)
}

/// [`wide`] over a volume of `units` payload units.
pub(super) fn wide_over(fills: usize, object_rights: usize, units: usize) -> Storage<TestPlatform> {
    wide_from(fills, &wide_config(object_rights, units))
}

pub(super) fn wide_config(object_rights: usize, units: usize) -> StorageConfig {
    StorageConfig {
        body_cap: 3 * BUFFER as usize,
        metadata_cap: Some(64),
        object_rights,
        volume: crate::storage::test_volume(units * IO_UNIT, 8),
        ..storage_config(8)
    }
}

pub(super) fn wide_from(fills: usize, config: &StorageConfig) -> Storage<TestPlatform> {
    let fill_records = [fills];
    let index = IndexConfig {
        fills: &fill_records,
        ..index_config(&[8], (1, 1), 1)
    };
    let storage = storage_from(config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
}

/// Reservations of no metadata and one unit of body, taken on `storage` until it refuses one: the grants in the
/// order the storage gave them, and that refusal. Each grant keeps its slot and its extent while the caller holds
/// it. The fixture judges nothing: a caller reads the grants' extents and the refusal's kind.
pub(super) fn reserve_until_refused(
    storage: &Storage<TestPlatform>,
) -> (Vec<ExtentReservation<'_, TestPlatform>>, ReserveError) {
    let mut granted = Vec::new();
    loop {
        match storage.reserve(Some(0), Some(IO_UNIT), &mut budget()) {
            Ok(reservation) => granted.push(reservation),
            Err(refusal) => return (granted, refusal),
        }
    }
}

/// `len` bytes from `seed`: 32 generator words fill the first 256-byte
/// line. Each later line starts with the generator's next word and copies
/// its remaining bytes from the corresponding positions in the first line,
/// so a shorter payload is a prefix of a longer one.
pub(super) fn bytes(len: usize, seed: u64) -> Vec<u8> {
    const LINE: usize = 256;
    let mut rng = SplitMix64::new(seed);
    let mut first = [0; LINE];
    for word in first.as_chunks_mut::<8>().0 {
        *word = rng.next_u64().to_le_bytes();
    }
    let mut out = vec![0; len.next_multiple_of(LINE)];
    if let Some((head, rest)) = out.as_chunks_mut::<LINE>().0.split_first_mut() {
        *head = first;
        for line in rest {
            *line = first;
            line[..8].copy_from_slice(&rng.next_u64().to_le_bytes());
        }
    }
    out.truncate(len);
    out
}

#[test]
fn bytes_fill_the_first_line_eight_bytes_per_draw() {
    let mut rng = SplitMix64::new(7);
    let (first, second) = (rng.next_u64().to_le_bytes(), rng.next_u64().to_le_bytes());
    assert_eq!(bytes(13, 7), [&first[..], &second[..5]].concat());
    assert_eq!(bytes(8, 7), first);
    assert!(bytes(0, 7).is_empty());
}

#[test]
fn bytes_repeat_the_first_line_under_later_line_words_and_keep_prefixes() {
    let mut rng = SplitMix64::new(7);
    let words: Vec<_> = (0..33).map(|_| rng.next_u64().to_le_bytes()).collect();
    let payload = bytes(600, 7);
    assert_eq!(payload[..256], words[..32].concat());
    assert_eq!(payload[256..264], words[32]);
    assert_eq!(payload[264..512], payload[8..256]);
    assert_eq!(bytes(300, 7), payload[..300]);
}

/// The extent `fill` holds.
fn locator_of(
    storage: &Storage<TestPlatform>,
    fill: &WritableFill<'_, '_, TestPlatform>,
) -> ExtentLocator {
    storage.live_pool().unwrap().records()[fill.id().slot_index()].locator()
}

fn refs(storage: &Storage<TestPlatform>, slot: usize) -> usize {
    storage.live_pool().unwrap().refs(slot)
}

/// Executes each of `tokens` in turn and returns the unit-rounded span of
/// `locator`'s extent each one changed, as offsets from the extent's start:
/// the extent holds `0xEE` before, and every command writes a whole
/// segment whose first and last units hold a byte other than `0xEE`.
fn landed(
    storage: &Storage<TestPlatform>,
    control: &SimControl,
    locator: ExtentLocator,
    tokens: &[CommandToken],
) -> Vec<(usize, usize)> {
    let unit = IO_UNIT;
    tokens
        .iter()
        .map(|&token| {
            let before = extent(storage, control, locator);
            control.execute(token);
            let after = extent(storage, control, locator);
            let changed: Vec<usize> = (0..after.len())
                .filter(|&at| after[at] != before[at])
                .collect();
            let first = changed[0] / unit * unit;
            let end = (changed[changed.len() - 1] + 1).next_multiple_of(unit);
            (first, end - first)
        })
        .collect()
}

fn queue_full() -> SubmitRefusal {
    SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    }
}

/// Retires what the tests left and returns every extent: invalidation of
/// `keys`, grace and service, then the fill records.
fn retire_all(storage: &Storage<TestPlatform>, keys: &[Key]) {
    for key in keys {
        let _ = invalidate(storage, key);
    }
    for _ in 0..4 {
        let _ = storage.certify(&mut WorkBudget::new(1 << 12)).unwrap();
        storage.service(&mut WorkBudget::new(1 << 12)).unwrap();
    }
    service(storage);
}

/// A record built from independent metadata and body streams through
/// `receive` in pieces of several sizes, publishes, and reads back through
/// `Volume::read`, from the publisher's lease and from a lookup's, equal to
/// the bytes the test built, at and around unit, window and buffer
/// boundaries of the record.
#[test]
fn received_records_read_back_equal_at_unit_window_and_buffer_boundaries() {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let mut lengths = vec![0, 1, 13];
    for boundary in [
        IO_UNIT,
        2 * IO_UNIT,
        CHUNK as usize,
        BUFFER as usize,
        2 * BUFFER as usize,
    ] {
        for delta in [-1i64, 0, 1] {
            let record = (boundary as i64 + delta) as u64;
            // The payload whose header and payload end nearest `record`.
            let payload = (0..=record)
                .rev()
                .find(|&p| header_bytes(p, CHUNK) + p <= record)
                .unwrap();
            lengths.push(payload as usize);
        }
    }
    for (index, &len) in lengths.iter().enumerate() {
        for piece in [1, 997, 1 << 20] {
            if piece == 1 && len > 20_000 {
                continue;
            }
            let k = key(index as u8 + 1);
            let metadata = len.min(64).min(index * 5);
            let payload = bytes(len, (index * 7 + piece) as u64);
            let mut fill = reserve(&storage, &k, metadata, len - metadata).unwrap();
            super::volume_fixture::receive_all(
                &mut fill,
                &mut dev.volume,
                &dev.control,
                &payload,
                piece,
            );
            settle(&mut dev.volume, &dev.control);
            assert!(fill.is_ready(&dev.volume), "len {len} piece {piece}");
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap();
            let delivered = super::volume_fixture::read_back(&mut dev.volume, &dev.control, &lease);
            assert_eq!(delivered.status, super::ReadStatus::Complete, "len {len}");
            assert_eq!(delivered.bytes, payload, "len {len} piece {piece}");
            let mut reader = storage.register().unwrap();
            let hit = lookup(&mut reader, &k, RETRIES).unwrap();
            assert_eq!(dev.read(&hit), payload, "len {len} piece {piece}");
            drop((hit, lease, reader));
            retire_all(&storage, &[k]);
        }
    }
}

/// A pool of 64 slots over `units` payload units, with 16 fill records.
fn pool_of(units: usize) -> Storage<TestPlatform> {
    pool_holding(units, 3 * BUFFER as usize, 0)
}

/// [`pool_of`] for bodies of `body_cap` bytes, with `block_roots` blocks for objects of several extents.
fn pool_holding(units: usize, body_cap: usize, block_roots: usize) -> Storage<TestPlatform> {
    let mut volume = crate::storage::test_volume(units * IO_UNIT, 64);
    volume.block_roots = block_roots;
    let config = StorageConfig {
        body_cap,
        volume,
        ..wide_config(8, units)
    };
    let index = IndexConfig {
        fills: &[16],
        ..index_config(&[64], (1, 1), 1)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
}

/// Takes every free slot of the window that places `key`, each with one page, as a full table leaves the window.
pub(crate) fn window_taken<'s>(
    storage: &'s Storage<TestPlatform>,
    key: &Key,
) -> Vec<ExtentReservation<'s, TestPlatform>> {
    let attempt = begin(storage, key).unwrap();
    let (live, root) = storage.live().unwrap();
    let start =
        super::free::window_of(attempt.fingerprint(), live.descriptor().slot_count).unwrap();
    let window = start..start + super::free::WINDOW;
    let caps = (root.metadata_cap, root.body_cap);
    let layout =
        super::layout::AllocationLayout::new(Some(0), Some(1), caps.0, caps.1, &storage.record);
    let mut held = Vec::new();
    while window
        .clone()
        .any(|slot| storage.slot_state(SlotIndex(slot)).unwrap().0 == SlotState::Free)
    {
        let fingerprint = Some(attempt.fingerprint());
        let claim = storage.reserve_layout(live, layout.unwrap(), fingerprint, &mut budget());
        held.push(claim.unwrap().0);
    }
    attempt.abort();
    service(storage);
    held
}

/// Reserves for an object of `metadata` and `body` bytes under `key` from the claims of `ahead`, which takes more
/// where it holds none.
fn reserve_from<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    (ahead, more): (&mut ClaimsAhead<'s, TestPlatform>, bool),
    key: &Key,
    lengths: (usize, usize),
) -> Result<WritableFill<'s, 'a, TestPlatform>, FillReserveError> {
    reserve_within(storage, (ahead, more), key, lengths, &mut budget())
}

/// [`reserve_from`] on `budget`.
fn reserve_within<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    (ahead, more): (&mut ClaimsAhead<'s, TestPlatform>, bool),
    key: &Key,
    (metadata, body): (usize, usize),
    budget: &mut WorkBudget,
) -> Result<WritableFill<'s, 'a, TestPlatform>, FillReserveError> {
    let admitted = admit(storage, metadata, body);
    (begin(storage, key).unwrap())
        .reserve_from(
            Some((ahead, more)),
            admitted,
            Some(metadata),
            Some(body),
            TRIES,
            budget,
        )
        .map_err(|(refusal, _)| refusal)
}

fn filling(storage: &Storage<TestPlatform>) -> usize {
    partition(storage).1.filling
}

/// The first upload whose window is full takes eight claims in its hold of the pool gate. The next uploads reserve
/// while another holder keeps that gate, so a form that takes a hold for each of them is refused `Contended`. Each
/// writes a record of another length into a claimed page, among them an empty one and one that fills its page to the
/// last byte. The ledger names each payload byte once it is published, each object reads back as it was sent, and
/// behind the last removal and the claims' return the pool stands as it stood.
#[test]
fn uploads_of_one_page_take_claims_that_an_earlier_hold_took_ahead_and_store_records_of_their_own_length()
 {
    let storage = pool_of(128);
    let buffers = arena_with(4, 17);
    let mut dev = Device::new(&storage, &buffers);
    let fits = (0..IO_UNIT as u64)
        .rev()
        .find(|&payload| header_bytes(payload, CHUNK) + payload == IO_UNIT as u64);
    let page = fits.expect("a payload that fills one page") as usize;
    let lengths = [
        (4, 20),
        (0, 0),
        (16, 200),
        (0, page),
        (64, 1_000),
        (0, 1),
        (8, 3_000),
        (0, 513),
    ];
    let keys: Vec<Key> = (1..=lengths.len() as u8).map(key).collect();
    let held: Vec<_> = keys
        .iter()
        .flat_map(|key| window_taken(&storage, key))
        .collect();
    let before = partition(&storage);
    let mut ahead = ClaimsAhead::new();
    let mut fills = vec![reserve_from(&storage, (&mut ahead, true), &keys[0], lengths[0]).unwrap()];
    assert_eq!(
        filling(&storage),
        held.len() + AHEAD,
        "one hold took eight claims"
    );
    let gate = storage.live_pool().unwrap().lock().unwrap();
    for (key, &lengths) in keys.iter().zip(&lengths).skip(1) {
        fills.push(
            reserve_from(&storage, (&mut ahead, true), key, lengths).expect("a claim taken ahead"),
        );
    }
    drop(gate);
    assert_eq!(filling(&storage), held.len() + AHEAD);
    let mut resident = 0;
    for (n, (mut fill, (metadata, body))) in fills.into_iter().zip(lengths).enumerate() {
        let payload = bytes(metadata + body, n as u64);
        let slot = fill.id().slot_index();
        super::volume_fixture::receive_all(
            &mut fill,
            &mut dev.volume,
            &dev.control,
            &payload,
            1 << 20,
        );
        settle(&mut dev.volume, &dev.control);
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        resident += payload.len();
        assert_eq!(
            partition(&storage).0.resident,
            resident,
            "{metadata} and {body} bytes"
        );
        conserved_at(&storage, slot, (SlotState::Resident, false));
        let record = header_bytes(payload.len() as u64, CHUNK) + payload.len() as u64;
        let end = storage.live_pool().unwrap().records()[slot]
            .locator()
            .record_end();
        assert_eq!(
            end,
            record.next_multiple_of(512),
            "a read ends with the record's last sector"
        );
        assert_eq!(dev.read(&lease), payload, "{metadata} and {body} bytes");
    }
    retire_all(&storage, &keys);
    assert_eq!(partition(&storage), before);
}

/// A claim whose window holds a free slot takes that slot and none ahead, so the order of a table with room stays.
/// An upload of two pages, one that asks for none ahead and one beside a standing promise take none.
#[test]
fn a_claim_takes_none_ahead_from_a_window_with_a_free_slot_for_two_pages_or_beside_a_promise() {
    let storage = pool_of(128);
    let mut ahead = ClaimsAhead::new();
    let fill = reserve_from(&storage, (&mut ahead, true), &key(1), (4, 20)).unwrap();
    assert_eq!(
        (filling(&storage), ahead.is_empty()),
        (1, true),
        "a free slot in the window"
    );
    fill.abort();
    let held = window_taken(&storage, &key(2));
    let two = reserve_from(&storage, (&mut ahead, true), &key(2), (0, IO_UNIT)).unwrap();
    assert_eq!(
        (filling(&storage), ahead.is_empty()),
        (held.len() + 1, true),
        "two pages"
    );
    two.abort();
    service(&storage);
    let one = reserve_from(&storage, (&mut ahead, false), &key(2), (4, 20)).unwrap();
    assert_eq!(
        (filling(&storage), ahead.is_empty()),
        (held.len() + 1, true),
        "more is unset"
    );
    one.abort();
    service(&storage);
    let first = reserve_from(&storage, (&mut ahead, true), &key(2), (4, 20)).unwrap();
    assert_eq!(filling(&storage), held.len() + AHEAD);
    ahead.give_back();
    assert_eq!(
        filling(&storage),
        held.len() + 1,
        "each claim that waited is free again"
    );
    first.abort();

    let storage = pool_holding(256, TWO_EXTENT_BODY, 1);
    let held = window_taken(&storage, &key(2));
    let mut ahead = ClaimsAhead::new();
    let promise = storage.promise(Some(0), Some(TWO_EXTENT_BODY), &mut budget());
    let promise = promise.expect("premise: a promise of two extents");
    let beside = reserve_from(&storage, (&mut ahead, true), &key(2), (4, 20)).unwrap();
    assert_eq!(
        (filling(&storage), ahead.is_empty()),
        (held.len() + 2, true),
        "a promise stands"
    );
    beside.abort();
    drop(promise);
}

/// Claims that wait hold every free page but one, and an upload of two pages finds no room. They go back and the
/// upload gets its pages in the same call, on the least work that such an upload takes from a pool with room. The form
/// that keeps the claims refuses it for as long as no upload of one page comes, and the form that funds both claims
/// from one budget ends it `BudgetExhausted`.
#[test]
fn a_claim_refused_for_room_gives_the_waiting_claims_back_and_asks_once_more() {
    let roomy = pool_of(128);
    let taken = |work: &usize| {
        let none = (&mut ClaimsAhead::new(), true);
        let budget = &mut WorkBudget::new(*work);
        let two = reserve_within(&roomy, none, &key(2), (0, IO_UNIT), budget);
        service(&roomy);
        two.is_ok()
    };
    let least = (1..1_024)
        .find(taken)
        .expect("premise: an upload of two pages");
    let storage = pool_of(128);
    let mut held = window_taken(&storage, &key(1));
    let mut ahead = ClaimsAhead::new();
    let small = reserve_from(&storage, (&mut ahead, true), &key(1), (4, 20)).unwrap();
    held.extend(reserve_until_refused(&storage).0);
    let budget = &mut WorkBudget::new(least);
    let two = reserve_within(&storage, (&mut ahead, true), &key(2), (0, IO_UNIT), budget);
    let two = two.expect("the pages of the waiting claims");
    assert!(ahead.is_empty());
    two.abort();
    small.abort();
}

/// The claims of an earlier lineage serve no upload: they all go back, and a new hold takes eight. A withdrawal that
/// falls between the hand-over of a claim and its shard hold refuses the upload `Closed` and returns the claim, where
/// the form that skips that reading, as a claim of its own hold may, grants it.
#[test]
fn a_waiting_claim_is_judged_again_at_its_hand_over() {
    use crate::failover::serving::State;
    thread_local! {
        static WITHDRAWS: Cell<Option<&'static Storage<TestPlatform>>> = const { Cell::new(None) };
    }
    let storage = pool_of(128);
    let buffers = arena_with(4, 17);
    let dev = Device::new(&storage, &buffers);
    let keys = [1, 2, 3].map(key);
    let held: Vec<_> = (keys.iter())
        .flat_map(|key| window_taken(&storage, key))
        .collect();
    let mut ahead = ClaimsAhead::new();
    let mut take = |n: usize| reserve_from(&storage, (&mut ahead, true), &keys[n], (4, 20));
    let first = take(0).unwrap();
    let lineage = storage.readiness.lineage();
    storage.readiness.set_authority(State::Serving, lineage + 1);
    let second = take(1).unwrap();
    assert_eq!(
        filling(&storage),
        held.len() + 1 + AHEAD,
        "the claims of the earlier lineage went back, and a new hold took eight"
    );
    // SAFETY: the storage outlives the hook's one run, inside the reservation below.
    let lent: &'static Storage<TestPlatform> = unsafe { &*std::ptr::from_ref(&storage) };
    WITHDRAWS.with(|cell| cell.set(Some(lent)));
    INTERPOSE_BEFORE_REVALIDATION.with(|hook| {
        hook.set(Some(|_| {
            let _ = WITHDRAWS.with(Cell::take).unwrap().withdraw();
        }));
    });
    assert_eq!(take(2).err(), Some(FillReserveError::Closed));
    assert_eq!(
        filling(&storage),
        held.len() + AHEAD,
        "the refused upload's claim went back"
    );
    first.abort();
    second.abort();
    drop(dev);
}

/// A clock that shows one suspend and then runs on.
struct Woken(Cell<bool>, Cell<u64>);

impl crate::storage::ServingClock for Woken {
    fn now_us(&self) -> Option<u64> {
        self.1.set(self.1.get() + 1);
        (!self.0.get()).then(|| self.1.get())
    }

    fn clear_suspend(&mut self) {
        self.0.set(false);
    }

    fn suspended(&self) -> bool {
        self.0.get()
    }
}

/// A withdrawal, a wake from a suspend and a lost device each end the use of the claims that wait. The volume's turn
/// that sees one gives them all back, so no slot and no page stays with an owner that takes no upload.
#[test]
fn the_turn_that_sees_the_end_of_a_tenure_gives_the_waiting_claims_back() {
    for end in ["withdrawal", "wake", "lost device"] {
        let storage = pool_of(128);
        let buffers = arena_with(4, 17);
        let mut dev = Device::new(&storage, &buffers);
        let held = window_taken(&storage, &key(1));
        let (_, ahead) = dev.volume.storage_and_claims();
        let fill = reserve_from(&storage, (ahead, true), &key(1), (4, 20)).unwrap();
        let mut out = Vec::with_capacity(16);
        step(&mut dev.volume, &dev.control, &mut out);
        assert_eq!(
            filling(&storage),
            held.len() + AHEAD,
            "{end}: a turn that serves keeps them"
        );
        match end {
            "withdrawal" => {
                let _ = storage.withdraw();
            }
            "wake" => {
                let clock = Woken(Cell::new(true), Cell::new(1 << 40));
                dev.volume.set_serving_clock(Box::new(clock));
            }
            _ => dev.lose(),
        }
        step(&mut dev.volume, &dev.control, &mut out);
        assert_eq!(
            filling(&storage),
            held.len() + 1,
            "{end}: the upload's own claim alone stays"
        );
        fill.abort();
    }
}

/// The volume's close gives the waiting claims back, so nothing of them holds the storage's finalization.
#[test]
fn a_close_gives_the_claims_taken_ahead_back() {
    let storage = pool_of(128);
    let buffers = arena_with(4, 17);
    let mut dev = Device::new(&storage, &buffers);
    let held = window_taken(&storage, &key(1));
    let (_, ahead) = dev.volume.storage_and_claims();
    let fill = reserve_from(&storage, (ahead, true), &key(1), (4, 20)).unwrap();
    assert_eq!(filling(&storage), held.len() + AHEAD, "premise");
    fill.abort();
    let _ = dev.volume.close();
    assert_eq!(filling(&storage), held.len());
}

/// The payload offset where the first chunk of a `len`-byte payload ends: the first record window less the header.
/// Later chunks end at that offset plus `n * CHUNK`, up to the payload's length. A segment holds two windows, so the chunk ends at odd `n` are segment ends.
pub(super) fn first_chunk_end(len: usize) -> usize {
    (CHUNK - header_bytes(len as u64, CHUNK)) as usize
}

pub(super) fn whole(input: &[u8]) -> Part {
    Part {
        checksum: Crc32c::detect().checksum(input),
        taken: 0,
        behind: 0,
    }
}

/// Streams `bytes` into `fill` through `receive`, ticking the device after each call until the fill took them all.
pub(super) fn receive_plain<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    bytes: &[u8],
) {
    let mut out = Vec::with_capacity(16);
    let mut taken = 0;
    for _ in 0..64 {
        if taken == bytes.len() {
            return;
        }
        match fill.receive(&mut dev.volume, &bytes[taken..], &mut ample_io()) {
            Ok(count) => taken += count,
            Err(ReceiveError::TableFull | ReceiveError::PoolExhausted) => {}
            Err(error) => panic!("receive refused {error:?}"),
        }
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    panic!("the fill took {taken} of {} bytes", bytes.len());
}

/// Streams `payload` into `fill` and drives every write to its terminal.
/// The bytes from each `(start, end)` of `verified`, in order, go to `receive_verified` in one call under their crc32c, and every other byte goes through `receive`.
/// The device is idle at each verified call, so the volume has a buffer and a command for every segment the input completes and takes the input whole.
fn fill_verified<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    payload: &[u8],
    verified: &[(usize, usize)],
) {
    let mut at = 0;
    for &(start, end) in verified {
        receive_plain(dev, fill, &payload[at..start]);
        settle(&mut dev.volume, &dev.control);
        let input = &payload[start..end];
        assert_eq!(
            fill.receive_verified(&mut dev.volume, input, whole(input), &mut ample_io()),
            Ok(input.len()),
            "the volume takes the input at {start}..{end} whole"
        );
        at = end;
    }
    super::volume_fixture::receive_all(
        fill,
        &mut dev.volume,
        &dev.control,
        &payload[at..],
        BUFFER as usize,
    );
    settle(&mut dev.volume, &dev.control);
}

/// The offset of the first byte at which the extent `fill` holds on the device differs from the record the header encoder builds for `payload`, a body with no metadata, or `None` when the device holds exactly that record.
/// The encoder computes each chunk's crc32c over that chunk's bytes alone.
fn first_difference_from_the_encoded_record(
    storage: &Storage<TestPlatform>,
    dev: &Device<'_, '_>,
    fill: &WritableFill<'_, '_, TestPlatform>,
    key: Key,
    payload: &[u8],
) -> Option<usize> {
    let built = record_bytes(storage, key, fill.id(), SESSION, &[], payload);
    let stored = extent(storage, &dev.control, locator_of(storage, fill));
    assert_eq!(stored.len(), built.len());
    stored
        .iter()
        .zip(&built)
        .position(|(stored, built)| stored != built)
}

/// A record whose bytes arrived through `receive_verified` is, byte for byte, the record the header encoder builds from the payload, so every chunk checksum the fill derived from an input's crc32c is the crc32c of that chunk's bytes; the published record then reads back whole.
/// Each row's inputs meet the record's chunk ends in another way: inside one chunk, with the longer, the shorter or an equal part before a chunk end, ending at one, covering one whole chunk, across a segment's end, across several chunk ends, as the whole payload, and as inputs that follow one another.
#[test]
fn verified_inputs_store_the_record_the_encoder_builds_wherever_chunk_ends_fall() {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let len = 2 * BUFFER as usize + 6000;
    let (cut, chunk) = (first_chunk_end(len), CHUNK as usize);
    let rows = [
        ("inside one chunk", vec![(cut + 1000, cut + 5096)]),
        (
            "the longer part before a chunk end",
            vec![(cut - 6000, cut + 2000)],
        ),
        (
            "the shorter part before a chunk end",
            vec![(cut - 2000, cut + 6000)],
        ),
        (
            "equal parts around a chunk end",
            vec![(cut - 4096, cut + 4096)],
        ),
        ("ending at a chunk end", vec![(cut - 4096, cut)]),
        ("one whole chunk", vec![(cut, cut + chunk)]),
        (
            "the longer part before a segment end",
            vec![(cut + chunk - 6000, cut + chunk + 2000)],
        ),
        (
            "the shorter part before a segment end",
            vec![(cut + chunk - 2000, cut + chunk + 6000)],
        ),
        (
            "across three chunk ends",
            vec![(cut - 1000, cut + 2 * chunk + 3000)],
        ),
        ("the whole payload", vec![(0, len)]),
        (
            "inputs that follow one another",
            vec![(0, chunk), (chunk, 2 * chunk), (2 * chunk, 3 * chunk)],
        ),
    ];
    for (n, (row, verified)) in rows.iter().enumerate() {
        let k = key(n as u8 + 1);
        let payload = bytes(len, 40 + n as u64);
        let mut fill = reserve(&storage, &k, 0, len).unwrap();
        fill_verified(&mut dev, &mut fill, &payload, verified);
        assert_eq!(
            first_difference_from_the_encoded_record(&storage, &dev, &fill, k, &payload),
            None,
            "{row}"
        );
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert!(dev.read(&lease) == payload, "{row}");
        drop(lease);
        retire_all(&storage, &[k]);
    }
}

type Place = fn(usize) -> usize;

pub(super) fn cut(len: usize, first: usize) -> Vec<std::ops::Range<usize>> {
    let mut fragments = Vec::new();
    let mut at = 0;
    while at < len {
        let end = (at + if at == 0 { first } else { CHUNK as usize }).min(len);
        fragments.push(at..end);
        at = end;
    }
    fragments
}

fn lend_one<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    buffers: &'a super::device::BufferArena<TestPlatform>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    fragment: &[u8],
    placed: (usize, u32),
) -> super::device::Buffer<'a> {
    let place = fill.received();
    let buffer = lend_stated(dev, buffers, fill, fragment, placed);
    let checksum = Crc32c::detect().checksum(fragment);
    assert!(
        fill.verified(place, checksum),
        "the fill counts the piece it took"
    );
    buffer
}

fn lend_stated<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    buffers: &'a super::device::BufferArena<TestPlatform>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    fragment: &[u8],
    (place, checksum): (usize, u32),
) -> super::device::Buffer<'a> {
    let mut out = Vec::with_capacity(16);
    let mut buffer = buffers
        .acquire(super::device::PoolKind::ReadResponse)
        .unwrap();
    buffer.bytes_mut()[place..place + fragment.len()].copy_from_slice(fragment);
    let range = buffer.source(place..place + fragment.len()).unwrap();
    let mut piece = range.hold().unwrap();
    for round in 0.. {
        assert!(round < 64, "the fill takes the fragment");
        match fill.lend(&mut dev.volume, piece, checksum, &mut ample_io()) {
            Ok(()) => break,
            Err((held, ReceiveError::TableFull | ReceiveError::PoolExhausted)) => piece = held,
            Err((_, error)) => panic!("lend refused {error:?}"),
        }
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    buffer
}

fn header_sent<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    before: usize,
) -> (Result<usize, ReceiveError>, usize, bool) {
    let offered = fill.receive(&mut dev.volume, &[], &mut ample_io());
    settle(&mut dev.volume, &dev.control);
    let commands = super::volume_fixture::writes(&dev.control) - before;
    (offered, commands, fill.is_ready(&dev.volume))
}

fn counted(
    fill: &mut WritableFill<'_, '_, TestPlatform>,
    payload: &[u8],
    pieces: &[std::ops::Range<usize>],
) -> bool {
    let crc = Crc32c::detect();
    (pieces.iter()).all(|range| {
        let checksum = crc.checksum(&payload[range.clone()]);
        fill.verified(range.start as u64, checksum)
    })
}

#[test]
fn a_fill_that_sends_ahead_sends_its_header_s_command_with_its_last_payload_command_and_is_ready_when_every_piece_is_verified()
 {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.lend_ahead(true);
    let len = 2 * BUFFER as usize + 6000;
    let payload = bytes(len, 97);
    let crc = Crc32c::detect();
    let k = key(1);
    let mut fill = reserve(&storage, &k, 0, len).unwrap();
    let first = fill.lends(&dev.volume).unwrap();
    let before = super::volume_fixture::writes(&dev.control);
    let fragments = cut(len, first);
    let mut lent = Vec::new();
    for range in &fragments {
        let fragment = &payload[range.clone()];
        let placed = (IO_UNIT, crc.checksum(fragment));
        lent.push(lend_stated(&mut dev, &buffers, &mut fill, fragment, placed));
    }
    assert_eq!(lent.len(), 5, "premise: five fragments in three commands");
    assert_eq!(
        header_sent(&mut dev, &mut fill, before),
        (Ok(0), 3, false),
        "five pieces are owed: the three commands are written, the header's with the last payload command, and the fill is not ready"
    );
    assert!(counted(&mut fill, &payload, &fragments[..4]));
    assert_eq!(
        header_sent(&mut dev, &mut fill, before),
        (Ok(0), 3, false),
        "one piece is still owed"
    );
    assert!(counted(&mut fill, &payload, &fragments[4..]));
    assert_eq!(
        header_sent(&mut dev, &mut fill, before),
        (Ok(0), 3, true),
        "every piece is counted and every command ended: the fill is ready"
    );
    assert_eq!(
        first_difference_from_the_encoded_record(&storage, &dev, &fill, k, &payload),
        None
    );
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert!(dev.read(&lease) == payload);
    drop((lease, lent));
    retire_all(&storage, &[k]);
}

/// Offers `fill` eight empty receives, each followed by the device's terminals.
fn pumped<'s, 'a>(dev: &mut Device<'s, 'a>, fill: &mut WritableFill<'s, 'a, TestPlatform>) {
    for _ in 0..8 {
        let _ = fill.receive(&mut dev.volume, &[], &mut ample_io());
        settle(&mut dev.volume, &dev.control);
    }
}

/// A lent fill of 1,000, 4,096, 131,072 and 241,011 bytes, on a volume that sends ahead and on one that does not.
/// With every piece but the last lent and counted, the header's unit is unwritten on both. The last piece, lent
/// and owed, takes the header's command with it on the volume that sends ahead and leaves the header staged on
/// the other. On both the fill is ready only behind the count, which reads the fill's own copy of the checksum
/// word once the header's segment left, and the record on the drive is the one the encoder builds.
#[test]
fn a_fill_refused_by_another_storage_s_volume_asks_its_own_volume_whether_its_pieces_go_ahead() {
    let (storage, other) = (wide(2, 8), wide(2, 8));
    let (buffers, other_buffers) = (arena_with(8, 4), arena_with(8, 4));
    let mut dev = Device::new(&storage, &buffers);
    let mut foreign = Device::new(&other, &other_buffers);
    foreign.volume.lend_ahead(true);
    let len = 2 * BUFFER as usize + 6000;
    let payload = bytes(len, 53);
    let crc = Crc32c::detect();
    let k = key(1);
    let mut fill = reserve(&storage, &k, 0, len).unwrap();
    let first = fill.lends(&dev.volume).unwrap();
    let fragments = cut(len, first);
    let head = &payload[fragments[0].clone()];
    let mut packet = buffers
        .acquire(super::device::PoolKind::ReadResponse)
        .unwrap();
    packet.bytes_mut()[IO_UNIT..IO_UNIT + head.len()].copy_from_slice(head);
    let piece = packet.source(IO_UNIT..IO_UNIT + head.len()).unwrap();
    let piece = piece.hold().unwrap();
    let refused = fill.lend(
        &mut foreign.volume,
        piece,
        crc.checksum(head),
        &mut ample_io(),
    );
    assert_eq!(
        refused.map_err(|(_, refusal)| refusal),
        Err(ReceiveError::ForeignVolume)
    );
    assert_eq!(
        foreign.volume.report().lends,
        0,
        "the other storage's volume is asked nothing"
    );
    drop(packet);
    let before = super::volume_fixture::writes(&dev.control);
    let mut lent = Vec::new();
    for range in &fragments {
        let fragment = &payload[range.clone()];
        let placed = (IO_UNIT, crc.checksum(fragment));
        lent.push(lend_one(&mut dev, &buffers, &mut fill, fragment, placed));
    }
    let asked = dev.volume.report();
    assert_eq!(
        (asked.lends, asked.lends_checked),
        (1, 1),
        "the fill asks its own volume, which checks first"
    );
    assert_eq!(
        header_sent(&mut dev, &mut fill, before),
        (Ok(0), 3, true),
        "every command leaves behind the count of its pieces"
    );
    drop(lent);
    fill.abort();
    service(&storage);
}

#[test]
fn the_header_s_command_leaves_with_the_last_payload_piece_where_the_volume_sends_ahead_and_behind_the_count_elsewhere()
 {
    let config = StorageConfig {
        body_cap: 241_011,
        ..wide_config(8, 512)
    };
    let crc = Crc32c::detect();
    for (row, len) in [1_000_usize, 4_096, 131_072, 241_011]
        .into_iter()
        .enumerate()
    {
        for ahead in [true, false] {
            let storage = wide_from(2, &config);
            let buffers = arena_with(32, 4);
            let mut dev = Device::new(&storage, &buffers);
            dev.volume.lend_ahead(ahead);
            let payload = bytes(len, 70 + row as u64);
            let k = key(1);
            let mut fill = reserve(&storage, &k, 0, len).unwrap();
            let locator = locator_of(&storage, &fill);
            let fresh = extent(&storage, &dev.control, locator);
            let first = fill.lends(&dev.volume).unwrap();
            let fragments = cut(len, first);
            let (last, earlier) = fragments.split_last().unwrap();
            let said = format!("{len} bytes, ahead {ahead}");
            let mut lent = Vec::new();
            for range in earlier {
                let fragment = &payload[range.clone()];
                let placed = (IO_UNIT, crc.checksum(fragment));
                lent.push(lend_one(&mut dev, &buffers, &mut fill, fragment, placed));
            }
            pumped(&mut dev, &mut fill);
            let stored = extent(&storage, &dev.control, locator);
            assert!(
                stored[..IO_UNIT] == fresh[..IO_UNIT],
                "{said}: the header's unit is unwritten ahead of the last piece"
            );
            let piece = &payload[last.clone()];
            let word = crc.checksum(piece);
            lent.push(lend_stated(
                &mut dev,
                &buffers,
                &mut fill,
                piece,
                (IO_UNIT, word),
            ));
            pumped(&mut dev, &mut fill);
            let stored = extent(&storage, &dev.control, locator);
            assert_eq!(
                (
                    stored[..IO_UNIT] != fresh[..IO_UNIT],
                    fill.is_ready(&dev.volume)
                ),
                (ahead, false),
                "{said}: the last piece is owed"
            );
            assert!(fill.verified(last.start as u64, word), "{said}");
            pumped(&mut dev, &mut fill);
            assert!(fill.is_ready(&dev.volume), "{said}: every piece is counted");
            let built = record_bytes(&storage, k, fill.id(), dev.volume.session(), &[], &payload);
            assert!(
                extent(&storage, &dev.control, locator) == built,
                "{said}: the extent holds the record the header encoder builds"
            );
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap();
            assert!(dev.read(&lease) == payload, "{said}");
            drop((lease, lent));
            retire_all(&storage, &[k]);
        }
    }
}

/// Every command of a fill that sends ahead ended with success, the header's among them, and its last piece is
/// owed: `publish` refuses `Incomplete` and no read finds the object. The wrong form takes readiness from the
/// terminals alone.
#[test]
fn a_fill_whose_every_command_ended_with_a_piece_owed_is_refused_at_its_publication() {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.lend_ahead(true);
    let len = 2 * BUFFER as usize + 6000;
    let payload = bytes(len, 96);
    let crc = Crc32c::detect();
    let k = key(1);
    let mut fill = reserve(&storage, &k, 0, len).unwrap();
    let first = fill.lends(&dev.volume).unwrap();
    let before = super::volume_fixture::writes(&dev.control);
    let fragments = cut(len, first);
    let mut lent = Vec::new();
    for range in &fragments {
        let fragment = &payload[range.clone()];
        let placed = (IO_UNIT, crc.checksum(fragment));
        lent.push(lend_stated(&mut dev, &buffers, &mut fill, fragment, placed));
    }
    assert!(counted(&mut fill, &payload, &fragments[..4]));
    assert_eq!(
        header_sent(&mut dev, &mut fill, before),
        (Ok(0), 3, false),
        "the three commands ended and the fifth piece is owed"
    );
    let progress = fill.progress(&dev.volume);
    assert!(
        progress.is_ready(),
        "premise: every unit reached its terminal"
    );
    assert_eq!(
        fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .err(),
        Some(FillPublishError::Incomplete)
    );
    let mut reader = storage.register().unwrap();
    assert_eq!(
        lookup(&mut reader, &k, RETRIES).err(),
        Some(super::LookupError::Missing),
        "no read finds the object"
    );
    drop((reader, lent));
    settle(&mut dev.volume, &dev.control);
    service(&storage);
}

/// One offer of a fill that sends ahead carries four pieces, and an INVALIDATE of the key revokes the fill behind
/// the third. The fourth piece, which fills a command, is refused `Revoked` and no command leaves. The wrong
/// form reads the revocation at an offer's first piece alone and sends the command.
#[test]
fn a_revocation_between_two_pieces_of_one_offer_refuses_the_next_piece_and_sends_no_command() {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.lend_ahead(true);
    let len = 2 * BUFFER as usize + 6000;
    let payload = bytes(len, 95);
    let crc = Crc32c::detect();
    let k = key(1);
    let mut fill = reserve(&storage, &k, 0, len).unwrap();
    let first = fill.lends(&dev.volume).unwrap();
    let before = super::volume_fixture::writes(&dev.control);
    let (mut packets, mut pieces) = (Vec::new(), Vec::new());
    for range in cut(len, first).into_iter().take(4) {
        let fragment = &payload[range];
        let mut packet = buffers
            .acquire(super::device::PoolKind::ReadResponse)
            .unwrap();
        packet.bytes_mut()[IO_UNIT..IO_UNIT + fragment.len()].copy_from_slice(fragment);
        let piece = packet.source(IO_UNIT..IO_UNIT + fragment.len()).unwrap();
        pieces.push((piece.hold().unwrap(), crc.checksum(fragment)));
        packets.push(packet);
    }
    let mut offered = 0;
    let mut offer = pieces.into_iter().inspect(|_| {
        offered += 1;
        if offered == 4 {
            assert_eq!(invalidate(&storage, &k).unwrap().revoked, Some(1));
        }
    });
    let refused = fill.lend_offer(&mut dev.volume, &mut offer, &mut ample_io());
    let (taken, piece, refusal) = refused.unwrap_err();
    assert_eq!((taken, refusal), (3, ReceiveError::Revoked));
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        super::volume_fixture::writes(&dev.control) - before,
        0,
        "no command of the revoked fill leaves"
    );
    drop(piece);
    fill.abort();
    let mut out = Vec::with_capacity(16);
    let _ = dev.volume.poll_storage(0, &mut out);
    assert!(packets.iter().all(|packet| !packet.device_held()));
    drop(packets);
    service(&storage);
}

#[test]
fn a_corrupt_fragment_s_bytes_stand_on_the_drive_under_a_header_no_read_finds_and_its_fill_ends_as_an_aborted_one()
 {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.lend_ahead(true);
    let len = 2 * BUFFER as usize + 6000;
    let segment = BUFFER as usize;
    let crc = Crc32c::detect();
    for (row, corrupt) in [0_usize, 2].into_iter().enumerate() {
        let payload = bytes(len, 98 + row as u64);
        let k = key(row as u8 + 1);
        let mut fill = reserve(&storage, &k, 0, len).unwrap();
        let locator = locator_of(&storage, &fill);
        let fresh = extent(&storage, &dev.control, locator);
        let first = fill.lends(&dev.volume).unwrap();
        let before = super::volume_fixture::writes(&dev.control);
        let fragments = cut(len, first);
        let (mut lent, mut arrived) = (Vec::new(), Vec::new());
        for (n, range) in fragments.iter().enumerate() {
            let stated = crc.checksum(&payload[range.clone()]);
            let mut fragment = payload[range.clone()].to_vec();
            if n == corrupt {
                fragment[17] ^= 0x40;
            }
            let placed = (IO_UNIT, stated);
            lent.push(lend_stated(
                &mut dev, &buffers, &mut fill, &fragment, placed,
            ));
            arrived.push((fragment, stated));
        }
        assert!(counted(&mut fill, &payload, &fragments[..corrupt]));
        assert_eq!(
            header_sent(&mut dev, &mut fill, before),
            (Ok(0), 3, false),
            "corrupt {corrupt}: every command is out, the header's with the last payload command"
        );
        let place = fragments[corrupt].start as u64;
        assert!(
            !fill.verified(place, crc.checksum(&arrived[corrupt].0)),
            "corrupt {corrupt}: the pass behind the submits gives another crc32c than the record's word"
        );
        assert_eq!(
            fill.receive(&mut dev.volume, &[], &mut ample_io()),
            Err(ReceiveError::Refuted),
            "corrupt {corrupt}: the fill marked itself"
        );
        let stored = extent(&storage, &dev.control, locator);
        assert!(
            stored[..segment] != fresh[..segment],
            "corrupt {corrupt}: the header's segment stands on the drive, which no index row names"
        );
        let chunks = [&arrived[2].0[..], &arrived[3].0[..]].concat();
        assert!(
            stored[segment..2 * segment] == chunks[..],
            "corrupt {corrupt}: the lent chunks stand on the drive as they arrived"
        );
        fill.abort();
        settle(&mut dev.volume, &dev.control);
        assert!(
            lent.iter().all(|buffer| !buffer.device_held()),
            "corrupt {corrupt}: every reference returned"
        );
        let mut reader = storage.register().unwrap();
        assert_eq!(
            lookup(&mut reader, &k, RETRIES).err(),
            Some(super::LookupError::Missing),
            "corrupt {corrupt}: no read finds the object"
        );
        drop((reader, lent));
        service(&storage);
    }
}

#[test]
fn a_refuted_fill_takes_no_further_piece_sends_no_further_command_and_publishes_nothing() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum At {
        Mid,
        Out,
        Landed,
        Ready,
    }
    let len = 2 * BUFFER as usize + 6000;
    let crc = Crc32c::detect();
    let rows = [At::Mid, At::Out, At::Landed, At::Ready];
    for (n, at) in rows.into_iter().enumerate() {
        let storage = wide(2, 8);
        let buffers = arena_with(8, 4);
        let mut dev = Device::new(&storage, &buffers);
        dev.volume.lend_ahead(true);
        let payload = bytes(len, 60 + n as u64);
        let k = key(1);
        let mut fill = reserve(&storage, &k, 0, len).unwrap();
        let slot = fill.id().slot_index();
        let locator = locator_of(&storage, &fill);
        let fresh = extent(&storage, &dev.control, locator);
        let first = fill.lends(&dev.volume).unwrap();
        let fragments = cut(len, first);
        assert_eq!(
            fragments
                .iter()
                .map(|range| range.len())
                .collect::<Vec<_>>(),
            [8060, 8192, 8192, 8192, 6132],
            "premise: the second, third and fourth fragment have one length"
        );
        let (taken, corrupt) = match at {
            At::Mid => (3, Some(2)),
            At::Out | At::Landed => (5, Some(3)),
            At::Ready => (5, None),
        };
        let tokens = write_tokens(&dev.control).len();
        let mut lent = Vec::new();
        for (piece, range) in fragments[..taken].iter().enumerate() {
            let stated = crc.checksum(&payload[range.clone()]);
            let mut fragment = payload[range.clone()].to_vec();
            if corrupt == Some(piece) {
                fragment[17] ^= 0x40;
            }
            let placed = (IO_UNIT, stated);
            lent.push(lend_stated(
                &mut dev, &buffers, &mut fill, &fragment, placed,
            ));
        }
        let sent = write_tokens(&dev.control)[tokens..].to_vec();
        let said = format!("{at:?}");
        match at {
            At::Mid | At::Out => {
                sent.iter().for_each(|token| dev.control.hold(*token));
                let mut out = Vec::with_capacity(4);
                for _ in 0..4 {
                    step(&mut dev.volume, &dev.control, &mut out);
                    out.clear();
                }
            }
            At::Landed => settle(&mut dev.volume, &dev.control),
            At::Ready => {
                assert!(counted(&mut fill, &payload, &fragments), "{said}");
                assert_eq!(fill.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
                settle(&mut dev.volume, &dev.control);
                assert!(
                    fill.is_ready(&dev.volume),
                    "premise: {said}: the record's every command ended well"
                );
            }
        }
        if let Some(corrupt) = corrupt {
            assert!(
                counted(&mut fill, &payload, &fragments[..corrupt]),
                "{said}"
            );
        }
        let failed = &fragments[corrupt.unwrap_or(0)];
        if at == At::Mid {
            let mut altered = payload[failed.clone()].to_vec();
            altered[17] ^= 0x40;
            assert!(
                !fill.verified(failed.start as u64, crc.checksum(&altered)),
                "{said}: the pass's crc32c differs from the record's word"
            );
        } else {
            fill.refuted();
        }
        let commands = write_tokens(&dev.control).len();
        assert!(
            !fill.verified(failed.start as u64, crc.checksum(&payload[failed.clone()])),
            "{said}: a refuted fill counts no piece"
        );
        assert_eq!(
            fill.receive(&mut dev.volume, &[], &mut ample_io()),
            Err(ReceiveError::Refuted),
            "{said}"
        );
        let again = &payload[fragments[corrupt.unwrap_or(2)].clone()];
        let mut packet = buffers
            .acquire(super::device::PoolKind::ReadResponse)
            .unwrap();
        packet.bytes_mut()[IO_UNIT..IO_UNIT + again.len()].copy_from_slice(again);
        let piece = packet.source(IO_UNIT..IO_UNIT + again.len()).unwrap();
        let piece = piece.hold().unwrap();
        let received = fill.received();
        let refused = fill.lend(&mut dev.volume, piece, crc.checksum(again), &mut ample_io());
        assert_eq!(
            (refused.err().map(|(_, refusal)| refusal), fill.received()),
            (Some(ReceiveError::Refuted), received),
            "{said}: a second piece for the place of the one that failed is refused"
        );
        assert!(!packet.device_held(), "{said}: the refused piece came back");
        assert_eq!(
            (write_tokens(&dev.control).len(), fill.is_ready(&dev.volume)),
            (commands, false),
            "{said}: the refused offers send no command"
        );
        let out_now = fill.progress(&dev.volume).outstanding_commands as usize;
        let held = if matches!(at, At::Mid | At::Out) {
            sent.len()
        } else {
            0
        };
        assert_eq!(out_now, held, "{said}");
        assert_eq!(
            fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .err(),
            Some(FillPublishError::Incomplete),
            "{said}"
        );
        let mut reader = storage.register().unwrap();
        assert_eq!(
            lookup(&mut reader, &k, RETRIES).err(),
            Some(super::LookupError::Missing),
            "{said}: no read finds the object"
        );
        drop(reader);
        if held > 0 {
            let pass = storage.service(&mut WorkBudget::new(1 << 12)).unwrap();
            assert_eq!(
                (pass.held, refs(&storage, slot)),
                (1, 1),
                "{said}: the extent is held while a command is out"
            );
            assert!(
                lent.iter().any(|buffer| buffer.device_held()),
                "{said}: a lent piece stays with the device to its command's terminal"
            );
            sent.iter().for_each(|token| dev.control.release(*token));
        }
        settle(&mut dev.volume, &dev.control);
        assert_eq!(
            refs(&storage, slot),
            0,
            "{said}: the last terminal releases the right"
        );
        assert!(
            lent.iter().all(|buffer| !buffer.device_held()),
            "{said}: every reference returned"
        );
        if at != At::Ready {
            let stored = extent(&storage, &dev.control, locator);
            assert!(
                (stored[..IO_UNIT] == fresh[..IO_UNIT]) == (at == At::Mid),
                "{said}: the header's unit is written exactly where every piece arrived"
            );
        }
        drop((lent, packet));
        service(&storage);
    }
}

#[test]
fn a_fill_that_ends_with_a_piece_owed_publishes_nothing_and_keeps_its_units_to_the_last_terminal() {
    #[derive(Debug, Clone, Copy)]
    enum End {
        Publish,
        Abort,
        Fail,
        Drop,
    }
    let len = 2 * BUFFER as usize + 6000;
    let crc = Crc32c::detect();
    let rows = [End::Publish, End::Abort, End::Fail, End::Drop];
    for (n, end) in rows.into_iter().enumerate() {
        let storage = wide(2, 8);
        let buffers = arena_with(8, 4);
        let mut dev = Device::new(&storage, &buffers);
        dev.volume.lend_ahead(true);
        let payload = bytes(len, 80 + n as u64);
        let k = key(1);
        let mut fill = reserve(&storage, &k, 0, len).unwrap();
        let slot = fill.id().slot_index();
        let locator = locator_of(&storage, &fill);
        let fresh = extent(&storage, &dev.control, locator);
        let first = fill.lends(&dev.volume).unwrap();
        let tokens = write_tokens(&dev.control).len();
        let fragments = cut(len, first);
        let mut lent = Vec::new();
        for range in &fragments {
            let fragment = &payload[range.clone()];
            let placed = (IO_UNIT, crc.checksum(fragment));
            lent.push(lend_stated(&mut dev, &buffers, &mut fill, fragment, placed));
        }
        assert!(counted(&mut fill, &payload, &fragments[..4]));
        assert_eq!(fill.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
        let sent = write_tokens(&dev.control)[tokens..].to_vec();
        let said = format!("{end:?}");
        assert_eq!(
            sent.len(),
            3,
            "{said}: one piece is owed, and every command is out, the header's with the last payload command"
        );
        dev.control.hold(sent[0]);
        let mut out = Vec::with_capacity(4);
        for _ in 0..4 {
            step(&mut dev.volume, &dev.control, &mut out);
            out.clear();
        }
        let out_now = fill.progress(&dev.volume).outstanding_commands as usize;
        assert_eq!((out_now, refs(&storage, slot)), (1, 1), "{said}");
        match end {
            End::Publish => assert_eq!(
                fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                    .err(),
                Some(FillPublishError::Incomplete),
                "{said}"
            ),
            End::Abort => fill.abort(),
            End::Fail => fill.fail(super::row::FillFailure::DeviceError),
            End::Drop => drop(fill),
        }
        let pass = storage.service(&mut WorkBudget::new(1 << 12)).unwrap();
        assert_eq!(
            (pass.held, refs(&storage, slot)),
            (1, 1),
            "{said}: the extent is held while a command is out"
        );
        assert!(
            lent.iter().any(|buffer| buffer.device_held()),
            "{said}: a lent piece stays with the device to its command's terminal"
        );
        dev.control.release(sent[0]);
        settle(&mut dev.volume, &dev.control);
        assert_eq!(
            refs(&storage, slot),
            0,
            "{said}: the last terminal releases the right"
        );
        assert!(
            lent.iter().all(|buffer| !buffer.device_held()),
            "{said}: every reference returned"
        );
        let stored = extent(&storage, &dev.control, locator);
        assert_eq!(
            (
                write_tokens(&dev.control).len() - tokens,
                stored[..IO_UNIT] == fresh[..IO_UNIT]
            ),
            (sent.len(), false),
            "{said}: no end sends a further command, and the header's unit is written"
        );
        let mut reader = storage.register().unwrap();
        assert_eq!(
            lookup(&mut reader, &k, RETRIES).err(),
            Some(super::LookupError::Missing),
            "{said}"
        );
        drop((reader, lent));
        service(&storage);
    }
}

#[test]
fn a_copied_piece_under_4_096_bytes_is_held_to_its_stated_checksum_and_a_difference_refutes_its_fill()
 {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Short {
        Altered,
        FalseTag,
        True,
    }
    let crc = Crc32c::detect();
    let rows = [
        (20_000_usize, false, Short::Altered),
        (20_000, true, Short::Altered),
        (20_000, true, Short::FalseTag),
        (20_000, true, Short::True),
        (3_000, false, Short::Altered),
        (3_000, true, Short::FalseTag),
        (3_000, false, Short::True),
    ];
    for (row, (len, ahead, short)) in rows.into_iter().enumerate() {
        let storage = wide(2, 8);
        let buffers = arena_with(8, 4);
        let mut dev = Device::new(&storage, &buffers);
        dev.volume.lend_ahead(ahead);
        let payload = bytes(len, 41 + row as u64);
        let k = key(1);
        let mut fill = reserve(&storage, &k, 0, len).unwrap();
        let locator = locator_of(&storage, &fill);
        let fresh = extent(&storage, &dev.control, locator);
        let first = fill.lends(&dev.volume).unwrap();
        let fragments = cut(len, first);
        let (last, earlier) = fragments.split_last().unwrap();
        let said = format!("{len} bytes, ahead {ahead}, {short:?}");
        assert!(
            last.len() < 4096 && earlier.iter().all(|range| range.len() >= 4096),
            "premise: {said}: the last fragment alone is shorter than 4,096 bytes: {fragments:?}"
        );
        let mut lent = Vec::new();
        for range in earlier {
            let fragment = &payload[range.clone()];
            let placed = (IO_UNIT, crc.checksum(fragment));
            lent.push(lend_stated(&mut dev, &buffers, &mut fill, fragment, placed));
        }
        assert!(counted(&mut fill, &payload, earlier), "{said}");
        let before = super::volume_fixture::writes(&dev.control);
        let stated = crc.checksum(&payload[last.clone()]);
        let mut arrived = payload[last.clone()].to_vec();
        if short == Short::Altered {
            arrived[17] ^= 0x40;
        }
        let mut packet = buffers
            .acquire(super::device::PoolKind::ReadResponse)
            .unwrap();
        packet.bytes_mut()[IO_UNIT..IO_UNIT + arrived.len()].copy_from_slice(&arrived);
        let piece = packet.source(IO_UNIT..IO_UNIT + arrived.len()).unwrap();
        let piece = piece.hold().unwrap();
        let offered = fill.lend(&mut dev.volume, piece, stated, &mut ample_io());
        let place = last.start as u64;
        let pass = crc.checksum(&arrived);
        if short == Short::True {
            assert!(offered.is_ok(), "{said}: the fill takes the piece");
            assert!(fill.verified(place, pass), "{said}");
            assert_eq!(fill.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
            settle(&mut dev.volume, &dev.control);
            assert!(fill.is_ready(&dev.volume), "{said}");
            let built = record_bytes(&storage, k, fill.id(), dev.volume.session(), &[], &payload);
            assert!(
                extent(&storage, &dev.control, locator) == built,
                "{said}: the extent holds the record the header encoder builds"
            );
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap();
            assert!(dev.read(&lease) == payload, "{said}");
            drop((lease, lent, packet));
            retire_all(&storage, &[k]);
            continue;
        }
        if short == Short::Altered {
            assert_eq!(
                offered.err().map(|(_, refusal)| refusal),
                Some(ReceiveError::Refuted),
                "{said}: the bytes that arrived fold to another crc32c than the word stated for them"
            );
            assert!(!packet.device_held(), "{said}: the piece came back");
        } else {
            assert!(offered.is_ok(), "{said}: the fill takes the piece");
            fill.refuted();
        }
        assert!(
            !fill.verified(place, pass) && !fill.verified(place, stated),
            "{said}: the fill counts the piece under neither crc32c"
        );
        assert_eq!(
            fill.receive(&mut dev.volume, &[], &mut ample_io()),
            Err(ReceiveError::Refuted),
            "{said}"
        );
        settle(&mut dev.volume, &dev.control);
        let sent = super::volume_fixture::writes(&dev.control) - before;
        assert!(
            sent == 0 || ahead,
            "{said}: {sent} commands left behind the short piece"
        );
        let stored = extent(&storage, &dev.control, locator);
        assert!(
            (stored[..IO_UNIT] == fresh[..IO_UNIT]) != (ahead && short == Short::FalseTag)
                && !fill.is_ready(&dev.volume),
            "{said}: the header's unit is written exactly where the page left ahead of the tag's verdict"
        );
        assert_eq!(
            fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .err(),
            Some(FillPublishError::Incomplete),
            "{said}"
        );
        settle(&mut dev.volume, &dev.control);
        let mut reader = storage.register().unwrap();
        assert_eq!(
            lookup(&mut reader, &k, RETRIES).err(),
            Some(super::LookupError::Missing),
            "{said}: no read finds the object"
        );
        drop((reader, lent, packet));
        service(&storage);
    }
}

#[test]
fn a_place_counts_once_in_the_order_of_the_lends_and_no_other_verdict_makes_the_fill_ready() {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.lend_ahead(true);
    let len = 2 * BUFFER as usize + 6000;
    let payload = vec![0_u8; len];
    let crc = Crc32c::detect();
    let k = key(1);
    let mut fill = reserve(&storage, &k, 0, len).unwrap();
    let first = fill.lends(&dev.volume).unwrap();
    let before = super::volume_fixture::writes(&dev.control);
    let fragments = cut(len, first);
    let words: Vec<u32> = (fragments.iter())
        .map(|range| crc.checksum(&payload[range.clone()]))
        .collect();
    assert_eq!(
        (words[1], words[2]),
        (words[3], words[3]),
        "premise: three pieces of one length hold equal bytes, so their words are equal"
    );
    let mut lent = Vec::new();
    for (range, word) in fragments[..2].iter().zip(&words) {
        let fragment = &payload[range.clone()];
        lent.push(lend_stated(
            &mut dev,
            &buffers,
            &mut fill,
            fragment,
            (IO_UNIT, *word),
        ));
    }
    assert_eq!(
        (
            fill.receive(&mut dev.volume, &payload[..16], &mut ample_io()),
            fill.received()
        ),
        (Err(ReceiveError::Owed), fragments[1].end as u64),
        "while a piece is owed the fill takes payload by lend alone"
    );
    for (range, word) in fragments[2..].iter().zip(&words[2..]) {
        let fragment = &payload[range.clone()];
        lent.push(lend_stated(
            &mut dev,
            &buffers,
            &mut fill,
            fragment,
            (IO_UNIT, *word),
        ));
    }
    let place = |piece: usize| fragments[piece].start as u64;
    assert!(
        !fill.verified(place(1), words[1]),
        "a place behind the oldest piece owed"
    );
    assert!(fill.verified(place(0), words[0]));
    assert!(!fill.verified(place(0), words[0]), "the first place again");
    assert!(fill.verified(place(1), words[1]));
    assert!(
        !fill.verified(place(1), words[1]),
        "the second place again, whose word the third piece's equals"
    );
    assert!(
        !fill.verified(place(2) + 1, words[2]),
        "an offset inside a piece"
    );
    assert!(counted(&mut fill, &payload, &fragments[2..4]));
    assert_eq!(
        header_sent(&mut dev, &mut fill, before),
        (Ok(0), 3, false),
        "four places are counted and the fifth is owed: every command is out and no refused verdict made the fill ready"
    );
    assert!(fill.verified(place(4), words[4]));
    assert!(!fill.verified(place(4), words[4]), "no piece is owed");
    assert_eq!(header_sent(&mut dev, &mut fill, before), (Ok(0), 3, true));
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert!(dev.read(&lease) == payload);
    drop((lease, lent));
    retire_all(&storage, &[k]);
}

#[test]
fn a_fill_on_a_volume_whose_tenure_published_nothing_sends_no_command_ahead_of_its_pieces_count() {
    let len = 2 * BUFFER as usize + 6000;
    let crc = Crc32c::detect();
    for published in [false, true] {
        let storage = wide(2, 8);
        let buffers = arena_with(8, 4);
        let mut dev = Device::new(&storage, &buffers);
        if published {
            dev.volume.lend_ahead(true);
        }
        assert_eq!(dev.volume.lends_ahead(), published);
        let (old, payload) = (bytes(len, 7), bytes(len, 8));
        let k = key(1);
        let mut fill = reserve(&storage, &k, 0, len).unwrap();
        let locator = locator_of(&storage, &fill);
        let fresh = extent(&storage, &dev.control, locator);
        let first = fill.lends(&dev.volume).unwrap();
        let fragments = cut(len, first);
        let before = super::volume_fixture::writes(&dev.control);
        let said = format!("published {published}");
        let (mut lent, mut answers, mut sent) = (Vec::new(), Vec::new(), Vec::new());
        for (piece, range) in fragments.iter().enumerate() {
            let stated = crc.checksum(&payload[range.clone()]);
            let body = match piece {
                2 => &old[range.clone()],
                _ => &payload[range.clone()],
            };
            let mut packet = buffers
                .acquire(super::device::PoolKind::ReadResponse)
                .unwrap();
            packet.bytes_mut()[IO_UNIT..IO_UNIT + body.len()].copy_from_slice(body);
            let held = packet.source(IO_UNIT..IO_UNIT + body.len()).unwrap();
            let held = held.hold().unwrap();
            let offered = fill.lend(&mut dev.volume, held, stated, &mut ample_io());
            answers.push(offered.err().map(|(_, refusal)| refusal));
            sent.push(super::volume_fixture::writes(&dev.control) - before);
            lent.push(packet);
        }
        let altered = crc.checksum(&old[fragments[2].clone()]);
        assert_ne!(
            altered,
            crc.checksum(&payload[fragments[2].clone()]),
            "premise: the third piece's body has the earlier object's checksum and not its frame's"
        );
        let expected = match published {
            false => ([None, None, None, None, Some(ReceiveError::Owed)], [0; 5]),
            true => ([None; 5], [0, 0, 0, 1, 3]),
        };
        assert_eq!(
            (&answers[..], &sent[..]),
            (&expected.0[..], &expected.1[..]),
            "{said}: the write commands out behind each piece, none of them counted"
        );
        assert!(counted(&mut fill, &payload, &fragments[..2]), "{said}");
        assert!(
            !fill.verified(fragments[2].start as u64, altered),
            "{said}: the pass gives the altered body's crc32c"
        );
        assert_eq!(
            fill.receive(&mut dev.volume, &[], &mut ample_io()),
            Err(ReceiveError::Refuted),
            "{said}"
        );
        settle(&mut dev.volume, &dev.control);
        let stored = extent(&storage, &dev.control, locator);
        assert_eq!(
            (
                super::volume_fixture::writes(&dev.control) - before,
                stored == fresh
            ),
            (expected.1[4], !published),
            "{said}: the commands sent and the extent's bytes at the fill's end"
        );
        fill.abort();
        settle(&mut dev.volume, &dev.control);
        drop(lent);
        service(&storage);
    }
}

#[test]
fn a_fill_names_its_write_set_to_the_driver_at_each_of_its_commands_and_at_no_other() {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    let len = 2 * BUFFER as usize + 6000;
    let payload = bytes(len, 31);
    let k = key(1);
    let mut fill = reserve(&storage, &k, 0, len).unwrap();
    let (named, _) = dev.control.named_writes();
    let before = super::volume_fixture::writes(&dev.control);
    assert_eq!(
        fill.receive(&mut dev.volume, &payload, &mut ample_io()),
        Ok(len)
    );
    let (now, left) = dev.control.named_writes();
    assert_eq!(
        (
            super::volume_fixture::writes(&dev.control) - before,
            now - named,
            left
        ),
        (3, 3, None),
        "the fill's three commands, its header's segment among them, went under its write set's name, and no name stands behind them"
    );
    settle(&mut dev.volume, &dev.control);
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        dev.control.named_writes(),
        (now, None),
        "no write behind the fill's last command carries its name"
    );
    assert!(dev.read(&lease) == payload);
    drop(lease);
    retire_all(&storage, &[k]);
}

/// The caller keeps the returned `ReadResponse` buffers alive until the lent writes complete.
fn lend_all<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    buffers: &'a super::device::BufferArena<TestPlatform>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    payload: &[u8],
    place: impl Fn(usize) -> usize,
) -> Vec<super::device::Buffer<'a>> {
    let crc = Crc32c::detect();
    let first = fill.lends(&dev.volume).unwrap();
    let mut lent = Vec::new();
    for (n, range) in cut(payload.len(), first).into_iter().enumerate() {
        let fragment = &payload[range];
        let placed = (place(n), crc.checksum(fragment));
        lent.push(lend_one(dev, buffers, fill, fragment, placed));
    }
    super::volume_fixture::receive_all(fill, &mut dev.volume, &dev.control, &[], 1);
    lent
}

/// The 8_076-byte payload fills the first fragment exactly; 8_077 leaves one byte for the second. With its header, the 32_640-byte payload ends exactly at a segment boundary.
#[test]
fn a_lent_record_is_the_record_the_encoder_builds_for_every_cut_of_the_payload() {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    let lengths = [
        1,
        SMALL,
        8_076,
        8_077,
        8_192,
        15_743,
        32_640,
        2 * BUFFER as usize + 6000,
    ];
    assert_eq!(
        (first_chunk_end(8_076), 32_640 + header_bytes(32_640, CHUNK)),
        (8_076, 2 * u64::from(BUFFER)),
        "premise: one row is exactly the first fragment and one record ends at a segment's end"
    );
    let placements: [(&str, Place); 3] = [
        ("each fragment at a unit of its buffer", |_| IO_UNIT),
        ("each fragment off a unit", |_| 100),
        ("every second fragment off a unit", |n| {
            if n % 2 == 1 { IO_UNIT + 4 } else { 2 * IO_UNIT }
        }),
    ];
    let rows = lengths
        .iter()
        .flat_map(|&len| placements.iter().map(move |&placement| (len, placement)));
    for (n, (len, (placed, place))) in rows.enumerate() {
        let k = key(n as u8 + 1);
        let payload = bytes(len, 70 + n as u64);
        let mut fill = reserve(&storage, &k, 0, len).unwrap();
        let first = first_chunk_end(len).min(len);
        assert_eq!(fill.lends(&dev.volume), Some(first), "len {len}");
        let lent = lend_all(&mut dev, &buffers, &mut fill, &payload, place);
        settle(&mut dev.volume, &dev.control);
        assert!(fill.is_ready(&dev.volume), "len {len}, {placed}");
        assert_eq!(
            first_difference_from_the_encoded_record(&storage, &dev, &fill, k, &payload),
            None,
            "len {len}, {placed}"
        );
        assert!(
            lent.iter().all(|buffer| !buffer.device_held()),
            "len {len}, {placed}: every reference returned at its write's terminal"
        );
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert!(dev.read(&lease) == payload, "len {len}, {placed}");
        drop((lease, lent));
        retire_all(&storage, &[k]);
    }
}

#[test]
fn lend_returns_a_piece_off_the_cut_and_a_piece_for_an_object_of_several_extents() {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    let len = 20_000;
    let payload = bytes(len, 90);
    let mut fill = reserve(&storage, &key(1), 0, len).unwrap();
    let first = fill.lends(&dev.volume).unwrap();
    let crc = Crc32c::detect();
    let mut buffer = buffers
        .acquire(super::device::PoolKind::ReadResponse)
        .unwrap();
    buffer.bytes_mut()[IO_UNIT..IO_UNIT + first].copy_from_slice(&payload[..first]);
    for (received, off) in [
        (0, first - 1),
        (first, 4096),
        (first, CHUNK as usize + 4096),
    ] {
        if received > 0 && fill.received() == 0 {
            let piece = buffer.source(IO_UNIT..IO_UNIT + first).unwrap();
            let checksum = crc.checksum(&payload[..first]);
            let lent = fill.lend(
                &mut dev.volume,
                piece.hold().unwrap(),
                checksum,
                &mut ample_io(),
            );
            assert!(lent.is_ok(), "the first fragment");
        }
        let piece = buffer
            .source(IO_UNIT..IO_UNIT + off)
            .unwrap()
            .hold()
            .unwrap();
        let identity = piece.identity();
        let Err((held, refusal)) = fill.lend(&mut dev.volume, piece, 0, &mut ample_io()) else {
            panic!("a piece of {off} bytes at {received} is off the cut");
        };
        assert_eq!(
            (refusal, held.identity(), fill.received()),
            (ReceiveError::LengthExceeded, identity, received as u64),
            "a piece of {off} bytes at {received}"
        );
        assert!(
            buffer.device_held(),
            "the returned piece counts its reference"
        );
        drop(held);
        assert!(!buffer.device_held());
    }
    fill.abort();
    let several = two_extents(CHUNK as u32);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&several, &buffers);
    let admitted = admit(&several, 4, TWO_EXTENT_BODY);
    let mut fill = begin(&several, &key(2))
        .unwrap()
        .reserve_storage(
            admitted,
            Some(4),
            Some(TWO_EXTENT_BODY),
            TRIES,
            &mut budget(),
        )
        .unwrap();
    assert_eq!(fill.lends(&dev.volume), None);
    let buffer = buffers
        .acquire(super::device::PoolKind::ReadResponse)
        .unwrap();
    let piece = buffer.source(IO_UNIT..3 * IO_UNIT).unwrap().hold().unwrap();
    let refused = fill.lend(&mut dev.volume, piece, 0, &mut ample_io());
    assert!(matches!(refused, Err((_, ReceiveError::LengthExceeded))));
    fill.abort();
}

/// The record retains the frame's CRC32C for chunk 1. Because the lent buffer differs by one bit, the read delivers chunk 0 and reports `ChunkMismatch { index: 1 }`.
#[test]
fn a_byte_that_turns_in_a_lent_chunk_ahead_of_the_drive_s_read_fails_that_chunk_at_a_read() {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.lend_ahead(true);
    let len = 2 * BUFFER as usize + 6000;
    let payload = bytes(len, 92);
    let crc = Crc32c::detect();
    let mut fill = reserve(&storage, &key(1), 0, len).unwrap();
    let first = fill.lends(&dev.volume).unwrap();
    let mut lent = Vec::new();
    for (n, range) in cut(len, first).into_iter().enumerate() {
        let carried = crc.checksum(&payload[range.clone()]);
        let place = range.start as u64;
        let mut fragment = payload[range].to_vec();
        if n == 1 {
            fragment[4000] ^= 0x10;
        }
        lent.push(lend_stated(
            &mut dev,
            &buffers,
            &mut fill,
            &fragment,
            (IO_UNIT, carried),
        ));
        assert!(
            fill.verified(place, carried),
            "the check ran ahead of the turn"
        );
    }
    super::volume_fixture::receive_all(&mut fill, &mut dev.volume, &dev.control, &[], 1);
    settle(&mut dev.volume, &dev.control);
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    let delivered = super::volume_fixture::read_back(&mut dev.volume, &dev.control, &lease);
    assert_eq!(
        delivered.status,
        super::ReadStatus::ChunkMismatch { index: 1 },
        "the record stores the checksum the frame carried, so the turned byte fails its chunk"
    );
    assert!(
        delivered.bytes == payload[..first],
        "the read hands off the chunk ahead of it alone"
    );
    drop((lease, lent));
    retire_all(&storage, &[key(1)]);
}

#[test]
fn the_copying_road_and_the_lending_road_store_the_same_bytes_for_each_class_of_the_workload() {
    let config = StorageConfig {
        body_cap: 241_011,
        ..wide_config(8, 512)
    };
    let storage = wide_from(2, &config);
    let buffers = arena_with(32, 4);
    let mut dev = Device::new(&storage, &buffers);
    let fixed = header_bytes(0, CHUNK) as usize - 4;
    for (n, len) in [8_192, 15_743, 241_011, 8_076].into_iter().enumerate() {
        let (copied, lent) = (key(2 * n as u8 + 1), key(2 * n as u8 + 2));
        let payload = bytes(len, 93 + n as u64);
        let before = dev.volume.report();
        let mut fill = reserve(&storage, &copied, 0, len).unwrap();
        super::volume_fixture::receive_all(
            &mut fill,
            &mut dev.volume,
            &dev.control,
            &payload,
            1 << 20,
        );
        settle(&mut dev.volume, &dev.control);
        assert_eq!(
            first_difference_from_the_encoded_record(&storage, &dev, &fill, copied, &payload),
            None,
            "len {len}: the copying road"
        );
        let by_copy = extent(&storage, &dev.control, locator_of(&storage, &fill));
        let commands = super::volume_fixture::writes(&dev.control);
        fill.abort();
        let mut fill = reserve(&storage, &lent, 0, len).unwrap();
        let pieces = lend_all(&mut dev, &buffers, &mut fill, &payload, |_| IO_UNIT);
        settle(&mut dev.volume, &dev.control);
        assert_eq!(
            first_difference_from_the_encoded_record(&storage, &dev, &fill, lent, &payload),
            None,
            "len {len}: the lending road"
        );
        let by_lend = extent(&storage, &dev.control, locator_of(&storage, &fill));
        assert!(
            by_copy[fixed..] == by_lend[fixed..],
            "len {len}: the chunk table, the payload and the padding"
        );
        assert_eq!(
            super::volume_fixture::writes(&dev.control) - commands,
            commands_of(len),
            "len {len}: the lending road sends the copying road's commands"
        );
        let after = dev.volume.report();
        assert_eq!(
            (
                after.write_lists - before.write_lists,
                after.write_lists_copied - before.write_lists_copied
            ),
            ([0, 0, 15, 0][n], 0),
            "len {len}: the lending road's commands that carry a lent chunk, and no list copied"
        );
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert!(dev.read(&lease) == payload, "len {len}");
        drop((lease, pieces));
        retire_all(&storage, &[copied, lent]);
    }
}

fn commands_of(len: usize) -> usize {
    let record = header_bytes(len as u64, CHUNK) as usize + len;
    record.next_multiple_of(IO_UNIT).div_ceil(BUFFER as usize)
}

const AROUND: u8 = 0xEE;

/// `in_place` specifies whether the fill retains the packet reference after `lend` succeeds.
fn lend_edged<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    packet: &super::device::Buffer<'a>,
    (at, fragment): (usize, &[u8]),
    (front, in_place): (usize, bool),
) {
    let place = fill.received();
    let checksum = Crc32c::detect().checksum(fragment);
    let source = packet.source(at..at + fragment.len()).unwrap();
    // SAFETY: the case reads the packet through references it makes after the fill's calls returned.
    let mut piece = unsafe { source.hold_edged(front as u32) }.unwrap();
    let mut out = Vec::with_capacity(16);
    for round in 0.. {
        assert!(round < 64, "the fill takes the fragment");
        match fill.lend(&mut dev.volume, piece, checksum, &mut ample_io()) {
            Ok(()) => break,
            Err((held, ReceiveError::TableFull | ReceiveError::PoolExhausted)) => piece = held,
            Err((_, error)) => panic!("lend refused {error:?}"),
        }
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    assert_eq!(
        packet.device_held(),
        in_place,
        "the piece at {place}: the fill keeps the reference of a packet it reads in place"
    );
    assert!(fill.verified(place, checksum), "the piece at {place}");
}

fn lend_framed<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    buffers: &'a super::device::BufferArena<TestPlatform>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    fragment: &[u8],
    (front, around, in_place): (usize, u8, bool),
) -> super::device::Buffer<'a> {
    let mut packet = buffers
        .acquire(super::device::PoolKind::ReadResponse)
        .unwrap();
    let at = IO_UNIT + front;
    packet.bytes_mut().fill(around);
    packet.bytes_mut()[at..at + fragment.len()].copy_from_slice(fragment);
    lend_edged(dev, fill, &packet, (at, fragment), (front, in_place));
    packet
}

/// Lends `payload` as its PUT DATA frames lay it: the first fragment of several behind a pad of the record's header length, every other from its packet's second unit on.
pub(super) fn lend_frames<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    buffers: &'a super::device::BufferArena<TestPlatform>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    payload: &[u8],
    around: u8,
) -> Vec<super::device::Buffer<'a>> {
    let fragments = cut(payload.len(), fill.lends(&dev.volume).unwrap());
    let several = fragments.len() > 1;
    let header = header_bytes(payload.len() as u64, CHUNK) as usize;
    let mut packets = Vec::new();
    for (n, range) in fragments.into_iter().enumerate() {
        let front = if n == 0 && several { header } else { 0 };
        let laid = (front, around, several);
        packets.push(lend_framed(dev, buffers, fill, &payload[range], laid));
    }
    super::volume_fixture::receive_all(fill, &mut dev.volume, &dev.control, &[], 1);
    packets
}

/// PUT DATA frames reserve `IO_UNIT` bytes before each payload fragment. The first frame of a multi-frame record also reserves space for the record header.
pub(super) fn frames<'a>(
    buffers: &'a super::device::BufferArena<TestPlatform>,
    payload: &[u8],
    first: usize,
    around: u8,
) -> (
    Vec<super::device::Buffer<'a>>,
    Vec<(super::device::NicHold<'a>, u32)>,
) {
    let crc = Crc32c::detect();
    let fragments = cut(payload.len(), first);
    let header = match fragments.len() {
        1 => 0,
        _ => header_bytes(payload.len() as u64, CHUNK) as usize,
    };
    let (mut packets, mut pieces) = (Vec::new(), Vec::new());
    for (n, range) in fragments.iter().enumerate() {
        let front = if n == 0 { header } else { 0 };
        let (at, fragment) = (IO_UNIT + front, &payload[range.clone()]);
        let mut packet = buffers
            .acquire(super::device::PoolKind::ReadResponse)
            .unwrap();
        packet.bytes_mut().fill(around);
        packet.bytes_mut()[at..at + fragment.len()].copy_from_slice(fragment);
        let source = packet.source(at..at + fragment.len()).unwrap();
        // SAFETY: the case reads the packet through references it makes after the fill's calls returned.
        let piece = unsafe { source.hold_edged(front as u32) }.unwrap();
        pieces.push((piece, crc.checksum(fragment)));
        packets.push(packet);
    }
    (packets, pieces)
}

/// This helper uses the PUT DATA layout of [`lend_frames`]. After `TableFull` or `PoolExhausted`, it steps the device and retries the refused piece with its original checksum. Once `lend_offer` succeeds, it checks each fragment with `fill.verified`.
fn offer_frames<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    buffers: &'a super::device::BufferArena<TestPlatform>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    payload: &[u8],
    around: u8,
) -> Vec<super::device::Buffer<'a>> {
    let first = fill.lends(&dev.volume).unwrap();
    let fragments = cut(payload.len(), first);
    let (packets, pieces) = frames(buffers, payload, first, around);
    let stated: Vec<u32> = pieces.iter().map(|(_, checksum)| *checksum).collect();
    let (mut offered, mut again, mut lent) = (pieces.into_iter(), None, 0);
    let mut out = Vec::with_capacity(16);
    for round in 0.. {
        assert!(round < 64, "the fill takes the offer");
        let mut offer = again.take().into_iter().chain(offered.by_ref());
        match fill.lend_offer(&mut dev.volume, &mut offer, &mut ample_io()) {
            Ok(_) => break,
            Err((taken, piece, ReceiveError::TableFull | ReceiveError::PoolExhausted)) => {
                lent += taken;
                again = Some((piece, stated[lent]));
            }
            Err((_, _, error)) => panic!("the offer refused {error:?}"),
        }
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    for (range, checksum) in fragments.iter().zip(stated) {
        assert!(
            fill.verified(range.start as u64, checksum),
            "the piece at {}",
            range.start
        );
    }
    super::volume_fixture::receive_all(fill, &mut dev.volume, &dev.control, &[], 1);
    packets
}

#[test]
fn a_fill_lent_as_its_frames_lie_stores_the_copying_road_s_bytes_and_reads_each_packet_in_place() {
    let lengths = [
        8_192, 15_743, 241_011, 8_076, 16_264, 16_265, 20_355, 20_356, 32_639, 32_640, 32_641,
    ];
    let last = |len: usize| {
        cut(len, first_chunk_end(len))
            .last()
            .map(|range| range.len())
    };
    assert_eq!(
        (
            [16_264, 32_640].map(|len| header_bytes(len as u64, CHUNK) as usize + len),
            [16_265, 20_355, 20_356, 32_640].map(last),
        ),
        (
            [BUFFER as usize, 2 * BUFFER as usize],
            [
                Some(1),
                Some(IO_UNIT - 1),
                Some(IO_UNIT),
                Some(CHUNK as usize)
            ],
        ),
        "premise: two records end at a command's end, and last fragments hold one byte, a unit less one, one unit and two"
    );
    let fixed = header_bytes(0, CHUNK) as usize - 4;
    {
        let config = StorageConfig {
            body_cap: 241_011,
            ..wide_config(8, 512)
        };
        let storage = wide_from(2, &config);
        let buffers = arena_with(32, 4);
        let mut dev = Device::new(&storage, &buffers);
        for (n, len) in lengths.into_iter().enumerate() {
            let (copied, lent) = (key(2 * n as u8 + 1), key(2 * n as u8 + 2));
            let payload = bytes(len, 140 + n as u64);
            let mut fill = reserve(&storage, &copied, 0, len).unwrap();
            super::volume_fixture::receive_all(
                &mut fill,
                &mut dev.volume,
                &dev.control,
                &payload,
                1 << 20,
            );
            settle(&mut dev.volume, &dev.control);
            assert_eq!(
                first_difference_from_the_encoded_record(&storage, &dev, &fill, copied, &payload),
                None,
                "len {len}: the copying road"
            );
            let by_copy = extent(&storage, &dev.control, locator_of(&storage, &fill));
            fill.abort();
            let commands = super::volume_fixture::writes(&dev.control);
            let before = dev.volume.report();
            let mut fill = reserve(&storage, &lent, 0, len).unwrap();
            let packets = lend_frames(&mut dev, &buffers, &mut fill, &payload, AROUND);
            let several = packets.len() > 1;
            let sent = super::volume_fixture::writes(&dev.control) - commands;
            settle(&mut dev.volume, &dev.control);
            assert_eq!(
                first_difference_from_the_encoded_record(&storage, &dev, &fill, lent, &payload),
                None,
                "len {len}: the frames"
            );
            let by_lend = extent(&storage, &dev.control, locator_of(&storage, &fill));
            assert!(
                by_copy[fixed..] == by_lend[fixed..],
                "len {len}: the chunk table, the payload and the padding"
            );
            let after = dev.volume.report();
            let lists = if several { commands_of(len) as u64 } else { 0 };
            assert_eq!(
                (
                    sent,
                    after.write_lists - before.write_lists,
                    after.write_lists_copied - before.write_lists_copied
                ),
                (commands_of(len), lists, 0),
                "len {len}: one command a segment, the header's unit in the first segment's, each a list of packets and none copied"
            );
            if several {
                let header = header_bytes(len as u64, CHUNK) as usize;
                assert!(
                    packets[0].bytes()[IO_UNIT..IO_UNIT + header] == by_lend[..header],
                    "len {len}: the first packet's pad holds the record's header"
                );
                let body = last(len).unwrap();
                let (end, unit) = (IO_UNIT + body, (IO_UNIT + body).next_multiple_of(IO_UNIT));
                let packet = packets[packets.len() - 1].bytes();
                assert!(
                    packet[IO_UNIT..end] == payload[len - body..]
                        && packet[end..unit].iter().all(|&byte| byte == 0)
                        && packet[unit..].iter().all(|&byte| byte == AROUND),
                    "len {len}: the last body as it came, zeros to its unit's end, and the packet's rest as it lay"
                );
            }
            assert!(
                packets.iter().all(|packet| !packet.device_held()),
                "len {len}: every reference returned at its write's terminal"
            );
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap();
            assert!(dev.read(&lease) == payload, "len {len}");
            drop((lease, packets));
            retire_all(&storage, &[copied, lent]);
            let offered = key(100 + n as u8);
            let commands = super::volume_fixture::writes(&dev.control);
            let mut fill = reserve(&storage, &offered, 0, len).unwrap();
            dev.volume.lend_ahead(true);
            let packets = offer_frames(&mut dev, &buffers, &mut fill, &payload, AROUND);
            dev.volume.lend_ahead(false);
            let sent = super::volume_fixture::writes(&dev.control) - commands;
            settle(&mut dev.volume, &dev.control);
            let by_offer = extent(&storage, &dev.control, locator_of(&storage, &fill));
            assert!(
                sent == commands_of(len) && by_copy[fixed..] == by_offer[fixed..],
                "len {len}: one offer of every frame, sent ahead of its counts, stores the copying road's bytes in its commands"
            );
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap();
            assert!(dev.read(&lease) == payload, "len {len}: the offer");
            drop((lease, packets));
            retire_all(&storage, &[offered]);
        }
    }
}

/// Before each lend, `check` selects the device reference to hold through command submission: `None` takes none, `Some(true)` holds the body with `hold_inner`, and `Some(false)` holds the whole datagram. The return value counts copied payload bytes: a fragment counts when only the check's references remain immediately after the lend.
fn lend_checked<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    buffers: &'a super::device::BufferArena<TestPlatform>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    payload: &[u8],
    check: Option<bool>,
) -> usize {
    let fragments = cut(payload.len(), fill.lends(&dev.volume).unwrap());
    let several = fragments.len() > 1;
    let header = header_bytes(payload.len() as u64, CHUNK) as usize;
    let (mut copied, mut checks, mut packets) = (0, Vec::new(), Vec::new());
    for (n, range) in fragments.into_iter().enumerate() {
        let fragment = &payload[range];
        let at = IO_UNIT + if n == 0 && several { header } else { 0 };
        let mut packet = buffers
            .acquire(super::device::PoolKind::ReadResponse)
            .unwrap();
        packet.bytes_mut().fill(AROUND);
        packet.bytes_mut()[at..at + fragment.len()].copy_from_slice(fragment);
        let body = packet.source(at..at + fragment.len()).unwrap();
        let datagram = packet.source(0..at + fragment.len()).unwrap();
        let check = check.map(|inner| match inner {
            true => body.hold_inner().unwrap(),
            false => datagram.hold().unwrap(),
        });
        let held = u16::from(check.is_some());
        let place = fill.received();
        let checksum = Crc32c::detect().checksum(fragment);
        // SAFETY: The test reads `packet` through fresh references created after `fill.lend` returns `Ok(())`.
        let mut piece = unsafe { body.hold_edged((at - IO_UNIT) as u32) }.unwrap();
        let mut out = Vec::with_capacity(16);
        for round in 0.. {
            assert!(round < 64, "the fill takes the fragment");
            match fill.lend(&mut dev.volume, piece, checksum, &mut ample_io()) {
                Ok(()) => break,
                Err((back, ReceiveError::TableFull | ReceiveError::PoolExhausted)) => piece = back,
                Err((_, error)) => panic!("lend refused {error:?}"),
            }
            step(&mut dev.volume, &dev.control, &mut out);
            out.clear();
        }
        assert!(fill.verified(place, checksum), "the piece at {place}");
        if packet.device_references() == held {
            copied += fragment.len();
        }
        checks.push(check);
        packets.push(packet);
    }
    super::volume_fixture::receive_all(fill, &mut dev.volume, &dev.control, &[], 1);
    drop(checks);
    settle(&mut dev.volume, &dev.control);
    assert!(packets.iter().all(|packet| !packet.device_held()));
    copied
}

#[test]
fn a_check_s_reference_to_each_body_leaves_a_fill_s_copied_bytes_as_no_check_leaves_them() {
    let config = StorageConfig {
        body_cap: 241_011,
        ..wide_config(8, 512)
    };
    let storage = wide_from(2, &config);
    let buffers = arena_with(32, 4);
    let mut dev = Device::new(&storage, &buffers);
    for (n, len) in [8_192, 15_743, 241_011, 8_076].into_iter().enumerate() {
        let payload = bytes(len, 170 + n as u64);
        let fragments = cut(len, first_chunk_end(len));
        let (first, last) = (fragments[0].len(), fragments[fragments.len() - 1].len());
        let edges = match fragments.len() {
            1 => len,
            _ if last.is_multiple_of(IO_UNIT) => first,
            _ => first + last,
        };
        let in_place = if fragments.len() == 1 { len } else { 0 };
        let mut copied = [0; 3];
        for (arm, check) in [None, Some(true), Some(false)].into_iter().enumerate() {
            let k = key(3 * n as u8 + arm as u8 + 1);
            let before = dev.volume.report().write_lists_copied;
            let mut fill = reserve(&storage, &k, 0, len).unwrap();
            copied[arm] = lend_checked(&mut dev, &buffers, &mut fill, &payload, check);
            assert_eq!(
                first_difference_from_the_encoded_record(&storage, &dev, &fill, k, &payload),
                None,
                "len {len}, check {check:?}"
            );
            assert_eq!(
                dev.volume.report().write_lists_copied - before,
                0,
                "len {len}, check {check:?}: no list is copied at its flush"
            );
            fill.abort();
            retire_all(&storage, &[k]);
        }
        assert_eq!(
            copied,
            [in_place, in_place, edges],
            "len {len}: bytes copied with no check, with a check's inner reference to each body, and with a reference to each whole datagram"
        );
    }
}

#[test]
fn a_first_packet_s_pad_reaches_no_stored_byte() {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    let len = 2 * BUFFER as usize + 6000;
    let payload = bytes(len, 151);
    let fixed = header_bytes(0, CHUNK) as usize - 4;
    let mut stored: Vec<Vec<u8>> = Vec::new();
    for (n, around) in [0x00, 0x5A, 0xFF].into_iter().enumerate() {
        let k = key(n as u8 + 1);
        let mut fill = reserve(&storage, &k, 0, len).unwrap();
        let packets = lend_frames(&mut dev, &buffers, &mut fill, &payload, around);
        settle(&mut dev.volume, &dev.control);
        assert_eq!(
            first_difference_from_the_encoded_record(&storage, &dev, &fill, k, &payload),
            None,
            "a pad of {around:#04x}"
        );
        stored.push(extent(&storage, &dev.control, locator_of(&storage, &fill)));
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert!(dev.read(&lease) == payload, "a pad of {around:#04x}");
        drop((lease, packets));
        retire_all(&storage, &[k]);
    }
    assert!(
        stored
            .iter()
            .all(|record| record[fixed..] == stored[0][fixed..]),
        "the chunk table, the payload and the padding are the same under each pad"
    );
}

#[test]
fn a_second_reference_on_an_edged_packet_sends_its_fragment_by_the_copy_and_writes_no_edge() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Second {
        AtTheFirstLend,
        AheadOfTheSeal,
        AtTheLastLend,
    }
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    let len = 2 * BUFFER as usize + 6000;
    let header = header_bytes(len as u64, CHUNK) as usize;
    let arms = [
        Second::AtTheFirstLend,
        Second::AheadOfTheSeal,
        Second::AtTheLastLend,
    ];
    for (n, second) in arms.into_iter().enumerate() {
        let k = key(n as u8 + 1);
        let payload = bytes(len, 160 + n as u64);
        let before = dev.volume.report();
        let mut fill = reserve(&storage, &k, 0, len).unwrap();
        let fragments = cut(len, fill.lends(&dev.volume).unwrap());
        let (count, body) = (fragments.len(), fragments[fragments.len() - 1].len());
        let mut packets = Vec::new();
        let mut other = None;
        for (i, range) in fragments.into_iter().enumerate() {
            let fragment = &payload[range];
            let front = if i == 0 { header } else { 0 };
            let at = IO_UNIT + front;
            let mut packet = buffers
                .acquire(super::device::PoolKind::ReadResponse)
                .unwrap();
            packet.bytes_mut().fill(AROUND);
            packet.bytes_mut()[at..at + fragment.len()].copy_from_slice(fragment);
            let refused = match second {
                Second::AtTheFirstLend => i == 0,
                Second::AheadOfTheSeal => false,
                Second::AtTheLastLend => i == count - 1,
            };
            if refused {
                other = Some(packet.source(0..16).unwrap().hold().unwrap());
            }
            lend_edged(&mut dev, &mut fill, &packet, (at, fragment), (front, true));
            if second == Second::AheadOfTheSeal && i == 0 {
                other = Some(packet.source(0..16).unwrap().hold().unwrap());
            }
            packets.push(packet);
        }
        super::volume_fixture::receive_all(&mut fill, &mut dev.volume, &dev.control, &[], 1);
        settle(&mut dev.volume, &dev.control);
        assert_eq!(
            first_difference_from_the_encoded_record(&storage, &dev, &fill, k, &payload),
            None,
            "{second:?}"
        );
        let lay = |bytes: &[u8]| bytes.iter().all(|&byte| byte == AROUND);
        let copied = dev.volume.report().write_lists_copied - before.write_lists_copied;
        assert_eq!(
            (
                lay(&packets[0].bytes()[IO_UNIT..IO_UNIT + header]),
                lay(&packets[count - 1].bytes()[IO_UNIT + body..]),
                copied
            ),
            match second {
                Second::AtTheFirstLend => (true, false, 0),
                Second::AheadOfTheSeal => (true, false, 1),
                Second::AtTheLastLend => (false, true, 0),
            },
            "{second:?}: whether the pad and the last unit's rest lie as they came, and the lists the volume copied"
        );
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert!(dev.read(&lease) == payload, "{second:?}");
        drop((lease, other, packets));
        retire_all(&storage, &[k]);
    }
}

#[test]
fn a_packet_that_another_fill_s_command_reads_takes_no_header_into_its_pad() {
    let storage = wide(2, 8);
    let buffers = arena_with(16, 4);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.replaced();
    let crc = Crc32c::detect();
    let len = 2 * BUFFER as usize + 6000;
    let (header, first) = (
        header_bytes(len as u64, CHUNK) as usize,
        first_chunk_end(len),
    );
    let (ours, mut theirs) = (bytes(len, 170), bytes(len, 171));
    let units = IO_UNIT..IO_UNIT + CHUNK as usize;
    let mut shared = buffers
        .acquire(super::device::PoolKind::ReadResponse)
        .unwrap();
    shared.bytes_mut().fill(AROUND);
    shared.bytes_mut()[IO_UNIT + header..units.end].copy_from_slice(&ours[..first]);
    theirs[first..first + CHUNK as usize].copy_from_slice(&shared.bytes()[units.clone()]);
    let (k, other_key) = (key(1), key(2));
    let mut other = reserve(&storage, &other_key, 0, len).unwrap();
    let mut packets = Vec::new();
    for (n, range) in cut(len, first).into_iter().enumerate() {
        let fragment = &theirs[range.clone()];
        let checksum = crc.checksum(fragment);
        if n == 1 {
            let piece = shared.source(units.clone()).unwrap().hold().unwrap();
            let lent = other.lend(&mut dev.volume, piece, checksum, &mut ample_io());
            assert!(lent.is_ok() && other.verified(range.start as u64, checksum));
        } else {
            let placed = (IO_UNIT, checksum);
            packets.push(lend_one(&mut dev, &buffers, &mut other, fragment, placed));
        }
    }
    assert_eq!(other.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
    assert!(
        shared.device_held(),
        "premise: the other fill's header command, which reads the shared packet, is out"
    );
    let mut fill = reserve(&storage, &k, 0, len).unwrap();
    let piece = (IO_UNIT + header, &ours[..first]);
    lend_edged(&mut dev, &mut fill, &shared, piece, (header, true));
    assert!(
        shared.bytes()[IO_UNIT..IO_UNIT + header] == [AROUND; 256][..header],
        "the pad lies as it came while the other fill's command reads it"
    );
    for range in cut(len, first).into_iter().skip(1) {
        let laid = (0, AROUND, true);
        packets.push(lend_framed(
            &mut dev,
            &buffers,
            &mut fill,
            &ours[range],
            laid,
        ));
    }
    super::volume_fixture::receive_all(&mut fill, &mut dev.volume, &dev.control, &[], 1);
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        (
            first_difference_from_the_encoded_record(&storage, &dev, &fill, k, &ours),
            first_difference_from_the_encoded_record(&storage, &dev, &other, other_key, &theirs),
        ),
        (None, None),
        "both fills store the encoder's record"
    );
    for (fill, payload) in [(fill, ours), (other, theirs)] {
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert!(dev.read(&lease) == payload);
    }
    drop((shared, packets));
    retire_all(&storage, &[k, other_key]);
}

#[test]
fn an_ended_fill_s_references_return_at_the_volume_s_next_poll_and_the_drive_s_at_the_terminal() {
    for dropped in [false, true] {
        let storage = wide(2, 8);
        let buffers = arena_with(8, 4);
        let mut dev = Device::new(&storage, &buffers);
        dev.volume.lend_ahead(true);
        let len = 2 * BUFFER as usize + 6000;
        let payload = bytes(len, 94);
        let crc = Crc32c::detect();
        let mut fill = reserve(&storage, &key(1), 0, len).unwrap();
        let first = fill.lends(&dev.volume).unwrap();
        let before = super::volume_fixture::writes(&dev.control);
        let mut lent = Vec::new();
        for range in cut(len, first).into_iter().take(4) {
            let fragment = &payload[range];
            let placed = (IO_UNIT, crc.checksum(fragment));
            lent.push(lend_one(&mut dev, &buffers, &mut fill, fragment, placed));
        }
        let held = |lent: &[super::device::Buffer<'_>]| -> Vec<bool> {
            lent.iter().map(|buffer| buffer.device_held()).collect()
        };
        assert_eq!(
            (
                super::volume_fixture::writes(&dev.control) - before,
                held(&lent)
            ),
            (1, vec![false, true, true, true]),
            "premise, dropped {dropped}: the second segment's two chunks are at the drive, chunk 1 waits with the header's segment, and chunk 0 was copied"
        );
        match dropped {
            true => drop(fill),
            false => fill.abort(),
        }
        let mut out = Vec::with_capacity(16);
        let _ = dev.volume.poll_storage(0, &mut out);
        assert_eq!(
            held(&lent),
            [false, false, true, true],
            "dropped {dropped}: the volume's poll returns the reference the ended fill left with it, and the drive keeps its two"
        );
        settle(&mut dev.volume, &dev.control);
        assert_eq!(
            held(&lent),
            [false; 4],
            "dropped {dropped}: the write's terminal returns the drive's references"
        );
        drop(lent);
        service(&storage);
    }
}

#[test]
fn a_fill_lends_while_ended_fills_still_hold_every_run_of_the_volume() {
    let storage = wide(2, 8);
    let buffers = arena_with(16, 4);
    let mut dev = Device::new(&storage, &buffers);
    let len = 2 * BUFFER as usize + 6000;
    let crc = Crc32c::detect();
    let mut ended = Vec::new();
    for n in 0..2 {
        let payload = bytes(len, 96 + n);
        let mut fill = reserve(&storage, &key(n as u8 + 1), 0, len).unwrap();
        let first = fill.lends(&dev.volume).unwrap();
        for range in cut(len, first).into_iter().take(2) {
            let fragment = &payload[range];
            let placed = (IO_UNIT, crc.checksum(fragment));
            ended.push(lend_one(&mut dev, &buffers, &mut fill, fragment, placed));
        }
        fill.abort();
    }
    assert!(
        ended[1].device_held() && ended[3].device_held(),
        "premise: each ended fill left one reference with the volume, in the volume's two pairs of runs"
    );
    service(&storage);
    let (k, payload) = (key(3), bytes(len, 98));
    let mut fill = reserve(&storage, &k, 0, len).unwrap();
    let first = fill.lends(&dev.volume).unwrap();
    let mut lent = Vec::new();
    for range in cut(len, first).into_iter().take(2) {
        let fragment = &payload[range];
        let placed = (IO_UNIT, crc.checksum(fragment));
        lent.push(lend_one(&mut dev, &buffers, &mut fill, fragment, placed));
    }
    assert!(
        lent[1].device_held() && !ended[1].device_held() && !ended[3].device_held(),
        "the third fill's chunk is lent, in a pair an ended fill held, and the ended fills' references returned"
    );
    for range in cut(len, first).into_iter().skip(2) {
        let fragment = &payload[range];
        let placed = (IO_UNIT, crc.checksum(fragment));
        lent.push(lend_one(&mut dev, &buffers, &mut fill, fragment, placed));
    }
    super::volume_fixture::receive_all(&mut fill, &mut dev.volume, &dev.control, &[], 1);
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        first_difference_from_the_encoded_record(&storage, &dev, &fill, k, &payload),
        None
    );
    fill.abort();
    drop((lent, ended));
    service(&storage);
}

#[test]
fn a_lent_fill_s_header_that_waited_for_a_command_goes_as_its_list_at_the_next_empty_offer() {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.lend_ahead(true);
    let len = 2 * BUFFER as usize + 6000;
    let payload = bytes(len, 99);
    let crc = Crc32c::detect();
    let k = key(1);
    let mut fill = reserve(&storage, &k, 0, len).unwrap();
    let first = fill.lends(&dev.volume).unwrap();
    let fragments = cut(len, first);
    assert_eq!(
        fragments.len(),
        5,
        "premise: five fragments in three commands"
    );
    let before = dev.volume.report();
    let mut lent = Vec::new();
    for range in &fragments[..4] {
        let fragment = &payload[range.clone()];
        let placed = (IO_UNIT, crc.checksum(fragment));
        lent.push(lend_one(&mut dev, &buffers, &mut fill, fragment, placed));
    }
    let sent = |dev: &Device<'_, '_>| {
        let report = dev.volume.report();
        (
            report.writes_submitted - before.writes_submitted,
            report.write_lists - before.write_lists,
        )
    };
    assert_eq!(sent(&dev), (1, 1), "premise: the second segment's list");
    let last = &payload[fragments[4].clone()];
    let mut packet = buffers
        .acquire(super::device::PoolKind::ReadResponse)
        .unwrap();
    packet.bytes_mut()[IO_UNIT..IO_UNIT + last.len()].copy_from_slice(last);
    let piece = packet.source(IO_UNIT..IO_UNIT + last.len()).unwrap();
    let piece = piece.hold().unwrap();
    let mut one = WorkBudget::with_io(0, 1, usize::MAX);
    let offered = fill.lend(&mut dev.volume, piece, crc.checksum(last), &mut one);
    assert!(offered.is_ok(), "the fill takes the last fragment");
    assert_eq!(
        (sent(&dev), fill.submit_refused(), one.operations_used()),
        ((1, 1), true, 0),
        "a call that pays for one command sends neither the third segment's nor the header's"
    );
    assert!(fill.verified(fragments[4].start as u64, crc.checksum(last)));
    let mut none = WorkBudget::with_io(0, 0, usize::MAX);
    let refused = fill.receive(&mut dev.volume, &[], &mut none);
    assert!(
        matches!(refused, Err(ReceiveError::Budget(_))) && sent(&dev) == (1, 1),
        "an offer with no command to spend leaves the header's segment staged: {refused:?}"
    );
    let mut two = WorkBudget::with_io(0, 2, usize::MAX);
    assert_eq!(fill.receive(&mut dev.volume, &[], &mut two), Ok(0));
    assert_eq!(
        (sent(&dev), fill.submit_refused(), two.operations_used()),
        ((3, 2), false, 2),
        "the empty offer sends the header's command as the list it was refused as"
    );
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        first_difference_from_the_encoded_record(&storage, &dev, &fill, k, &payload),
        None
    );
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert!(dev.read(&lease) == payload);
    drop((lease, lent, packet));
    retire_all(&storage, &[k]);
}

const TILED: [(usize, usize); 3] = [(16_384, 16_384), (32_768, 8_192), (0, 16_384)];

#[test]
fn a_record_longer_than_one_command_tiles_its_extent_once_and_sends_its_first_segment_last() {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    let crc = Crc32c::detect();
    let rows: [(usize, &[(usize, usize)]); 4] = [
        (16_000, &[(0, 16_384)]),
        (16_300, &[(16_384, 4_096), (0, 16_384)]),
        (32_640, &[(16_384, 16_384), (0, 16_384)]),
        (38_768, &TILED),
    ];
    let headers = rows.map(|(len, _)| header_bytes(len as u64, CHUNK));
    assert_eq!(
        headers,
        [120, 120, 128, 132],
        "premise: the records are 16_120, 16_420, 32_768 and 38_900 bytes beside a command of 16_384"
    );
    for (row, (len, spans)) in rows.into_iter().enumerate() {
        for (road, lend) in ["copied", "lent at a unit", "lent as framed"]
            .into_iter()
            .enumerate()
        {
            let k = key(3 * row as u8 + 1 + road as u8);
            let payload = bytes(len, 70 + row as u64);
            let mut fill = reserve(&storage, &k, 0, len).unwrap();
            let locator = locator_of(&storage, &fill);
            let extent_len = locator.len_units() as usize * IO_UNIT;
            place(&storage, &dev.control, locator, &vec![0xEE; extent_len]);
            let tokens = write_tokens(&dev.control).len();
            let mut lent = Vec::new();
            if road == 2 {
                let fragments = cut(len, fill.lends(&dev.volume).unwrap());
                let several = fragments.len() > 1;
                for (n, range) in fragments.into_iter().enumerate() {
                    let front = match n == 0 && several {
                        true => header_bytes(len as u64, CHUNK) as usize,
                        false => 0,
                    };
                    let laid = (front, AROUND, several);
                    let fragment = &payload[range];
                    lent.push(lend_framed(&mut dev, &buffers, &mut fill, fragment, laid));
                }
                assert_eq!(fill.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
            } else if road == 1 {
                let first = fill.lends(&dev.volume).unwrap();
                for range in cut(len, first) {
                    let fragment = &payload[range.clone()];
                    let mut packet = buffers
                        .acquire(super::device::PoolKind::ReadResponse)
                        .unwrap();
                    packet.bytes_mut()[IO_UNIT..IO_UNIT + fragment.len()].copy_from_slice(fragment);
                    let piece = packet.source(IO_UNIT..IO_UNIT + fragment.len()).unwrap();
                    let piece = piece.hold().unwrap();
                    let checksum = crc.checksum(fragment);
                    let offered = fill.lend(&mut dev.volume, piece, checksum, &mut ample_io());
                    assert!(offered.is_ok(), "len {len}: the fill takes each fragment");
                    assert!(fill.verified(range.start as u64, checksum), "len {len}");
                    lent.push(packet);
                }
                assert_eq!(fill.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
            } else {
                assert_eq!(
                    fill.receive(&mut dev.volume, &payload, &mut ample_io()),
                    Ok(len)
                );
            }
            let submitted = write_tokens(&dev.control)[tokens..].to_vec();
            assert_eq!(
                landed(&storage, &dev.control, locator, &submitted),
                spans,
                "len {len}, lent {lend}: each command's place and length, in the order of the submits"
            );
            settle(&mut dev.volume, &dev.control);
            assert_eq!(
                first_difference_from_the_encoded_record(&storage, &dev, &fill, k, &payload),
                None,
                "len {len}, lent {lend}"
            );
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap();
            assert!(dev.read(&lease) == payload, "len {len}, lent {lend}");
            drop((lease, lent));
            retire_all(&storage, &[k]);
        }
    }
}

#[test]
fn a_drive_that_refuses_a_list_gets_the_segment_copied_and_holds_the_same_record() {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.lend_ahead(true);
    let len = 2 * BUFFER as usize + 6000;
    let payload = bytes(len, 95);
    let crc = Crc32c::detect();
    let k = key(1);
    let mut fill = reserve(&storage, &k, 0, len).unwrap();
    let first = fill.lends(&dev.volume).unwrap();
    let mut lent = Vec::new();
    for (n, range) in cut(len, first).into_iter().enumerate() {
        if n == 3 {
            dev.control.refuse_next(SubmitRefusal {
                reason: RefusalReason::Unsupported,
                code: None,
            });
        }
        let fragment = &payload[range];
        let placed = (IO_UNIT, crc.checksum(fragment));
        lent.push(lend_one(&mut dev, &buffers, &mut fill, fragment, placed));
        if n == 3 {
            assert!(
                !lent[2].device_held() && !lent[3].device_held(),
                "the copied segment returned its two references at its submit"
            );
        }
    }
    super::volume_fixture::receive_all(&mut fill, &mut dev.volume, &dev.control, &[], 1);
    settle(&mut dev.volume, &dev.control);
    let report = dev.volume.report();
    assert_eq!(
        (report.write_lists, report.write_lists_copied),
        (1, 1),
        "the header's command went as a list, and the refused segment was copied"
    );
    assert_eq!(
        first_difference_from_the_encoded_record(&storage, &dev, &fill, k, &payload),
        None
    );
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert!(dev.read(&lease) == payload);
    drop((lease, lent));
    retire_all(&storage, &[k]);
}

#[test]
fn a_piece_that_fails_its_own_check_is_copied_alone_and_the_pieces_around_it_stay_lent() {
    let config = StorageConfig {
        body_cap: 241_011,
        ..wide_config(8, 512)
    };
    let storage = wide_from(2, &config);
    let buffers = arena_with(32, 4);
    let other = arena_with(2, 1);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.replaced();
    let len = 241_011;
    let payload = bytes(len, 96);
    let crc = Crc32c::detect();
    let k = key(1);
    let mut fill = reserve(&storage, &k, 0, len).unwrap();
    let first = fill.lends(&dev.volume).unwrap();
    let fragments = cut(len, first);
    assert_eq!(fragments.len(), 30, "premise: thirty pieces");
    let before = dev.volume.report();
    let mut lent = Vec::new();
    for (n, range) in fragments.into_iter().enumerate() {
        let fragment = &payload[range];
        let from = if n == 2 { &other } else { &buffers };
        let placed = (IO_UNIT, crc.checksum(fragment));
        lent.push(lend_one(&mut dev, from, &mut fill, fragment, placed));
        if n == 2 {
            assert_eq!(
                (lent[1].device_held(), lent[2].device_held()),
                (true, false),
                "the second piece's reference stays with its run, and the third, of another arena, is copied at its lend"
            );
        }
    }
    super::volume_fixture::receive_all(&mut fill, &mut dev.volume, &dev.control, &[], 1);
    settle(&mut dev.volume, &dev.control);
    let after = dev.volume.report();
    assert_eq!(
        (
            after.write_lists - before.write_lists,
            after.write_lists_copied - before.write_lists_copied
        ),
        (15, 0),
        "every command carries a lent piece, the third piece's own among them, and no run is copied back"
    );
    assert_eq!(
        first_difference_from_the_encoded_record(&storage, &dev, &fill, k, &payload),
        None
    );
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert!(dev.read(&lease) == payload);
    drop((lease, lent));
    retire_all(&storage, &[k]);
}

#[test]
fn a_volume_that_closes_between_two_offers_takes_no_piece_of_the_second_and_sends_no_command() {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.replaced();
    let len = 2 * BUFFER as usize + 6000;
    let payload = bytes(len, 97);
    let crc = Crc32c::detect();
    let mut fill = reserve(&storage, &key(1), 0, len).unwrap();
    let first = fill.lends(&dev.volume).unwrap();
    let before = super::volume_fixture::writes(&dev.control);
    let (mut packets, mut pieces) = (Vec::new(), Vec::new());
    for range in cut(len, first).into_iter().take(4) {
        let fragment = &payload[range];
        let mut packet = buffers
            .acquire(super::device::PoolKind::ReadResponse)
            .unwrap();
        packet.bytes_mut()[IO_UNIT..IO_UNIT + fragment.len()].copy_from_slice(fragment);
        let piece = packet.source(IO_UNIT..IO_UNIT + fragment.len()).unwrap();
        pieces.push((piece.hold().unwrap(), crc.checksum(fragment)));
        packets.push(packet);
    }
    let second = pieces.split_off(3);
    let offered = fill.lend_offer(&mut dev.volume, &mut pieces.into_iter(), &mut ample_io());
    assert_eq!(
        (
            offered.map_err(|(taken, _, refusal)| (taken, refusal)),
            super::volume_fixture::writes(&dev.control) - before
        ),
        (Ok(3), 0),
        "premise: the first offer's three pieces fill no command, and the fourth would fill one"
    );
    let _ = dev.volume.close();
    let mut second = second.into_iter();
    let refused = fill.lend_offer(&mut dev.volume, &mut second, &mut ample_io());
    let (taken, piece, refusal) = refused.unwrap_err();
    assert_eq!((taken, refusal), (0, ReceiveError::Closed));
    assert_eq!(fill.received(), cut(len, first)[2].end as u64);
    assert_eq!(
        fill.receive(&mut dev.volume, &[], &mut ample_io()),
        Err(ReceiveError::Closed)
    );
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        super::volume_fixture::writes(&dev.control) - before,
        0,
        "the closed volume sends no command of the fill"
    );
    assert!(packets[3].device_held(), "the refusal hands the piece back");
    drop(piece);
    assert!(!packets[3].device_held());
    fill.abort();
    let mut out = Vec::with_capacity(16);
    let _ = dev.volume.poll_storage(0, &mut out);
    assert!(packets.iter().all(|packet| !packet.device_held()));
}

#[test]
fn a_fill_revoked_inside_one_offer_takes_no_later_piece_of_it_and_sends_no_command() {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.lend_ahead(true);
    let len = 2 * BUFFER as usize + 6000;
    let payload = bytes(len, 31);
    let crc = Crc32c::detect();
    let k = key(1);
    let mut fill = reserve(&storage, &k, 0, len).unwrap();
    let first = fill.lends(&dev.volume).unwrap();
    let before = super::volume_fixture::writes(&dev.control);
    let (mut packets, mut pieces) = (Vec::new(), Vec::new());
    for range in cut(len, first) {
        let fragment = &payload[range];
        let mut packet = buffers
            .acquire(super::device::PoolKind::ReadResponse)
            .unwrap();
        packet.bytes_mut()[IO_UNIT..IO_UNIT + fragment.len()].copy_from_slice(fragment);
        let piece = packet.source(IO_UNIT..IO_UNIT + fragment.len()).unwrap();
        pieces.push((piece.hold().unwrap(), crc.checksum(fragment)));
        packets.push(packet);
    }
    assert_eq!(pieces.len(), 5, "premise: five fragments");
    let mut offer = pieces.into_iter().enumerate().map(|(n, piece)| {
        if n == 2 {
            let ended = storage.invalidate(&k, TRIES, &mut budget());
            assert!(ended.is_ok(), "premise: the key's attempt is revoked");
        }
        piece
    });
    let offered = fill.lend_offer(&mut dev.volume, &mut offer, &mut ample_io());
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        (
            offered.map_err(|(taken, _, refusal)| (taken, refusal)),
            super::volume_fixture::writes(&dev.control) - before
        ),
        (Err((2, ReceiveError::Revoked)), 0),
        "the pieces behind the revocation stay with the caller and no command of the fill leaves"
    );
    drop(offer);
    fill.abort();
    let mut out = Vec::with_capacity(16);
    let _ = dev.volume.poll_storage(0, &mut out);
    assert!(packets.iter().all(|packet| !packet.device_held()));
    service(&storage);
}

/// The tuple gives body bytes, command bytes, and piece count. A sixteen-chunk command places the sixth offered piece inside the first segment.
const SIXTEEN: (usize, u32, usize) = (253_888, 131_072, 32);

fn sixteen_chunk_storage() -> (
    Storage<TestPlatform>,
    super::device::BufferArena<TestPlatform>,
) {
    let config = StorageConfig {
        body_cap: SIXTEEN.0,
        ..wide_config(8, 512)
    };
    let buffers = super::volume_fixture::pools_on(
        TestPlatform::heap(4096),
        (2 * SIXTEEN.2 as u32, SIXTEEN.1),
        (4, SIXTEEN.1),
        super::volume_fixture::maintenance_len(),
    );
    (wide_from(2, &config), buffers)
}

/// A revocation or a storage cutoff ahead of the sixth piece of an offer refuses that piece and sends no command. With no stop, the same offer stores the encoder's record in two commands.
#[test]
fn a_revocation_or_a_cutoff_inside_a_segment_s_run_refuses_the_next_piece_and_sends_no_command() {
    for stop in [
        None,
        Some(ReceiveError::Revoked),
        Some(ReceiveError::Closed),
    ] {
        let (storage, buffers) = sixteen_chunk_storage();
        let mut dev = Device::granting(&storage, &buffers, (SIXTEEN.1, 8));
        dev.volume.lend_ahead(true);
        let payload = bytes(SIXTEEN.0, 33);
        let k = key(1);
        let mut fill = reserve(&storage, &k, 0, SIXTEEN.0).unwrap();
        let locator = locator_of(&storage, &fill);
        let first = fill.lends(&dev.volume).unwrap();
        let before = super::volume_fixture::writes(&dev.control);
        let (packets, pieces) = frames(&buffers, &payload, first, AROUND);
        assert_eq!(pieces.len(), SIXTEEN.2, "premise: thirty-two fragments");
        let stated: Vec<u32> = pieces.iter().map(|(_, checksum)| *checksum).collect();
        let mut offer = pieces.into_iter().enumerate().map(|(n, piece)| {
            match stop.filter(|_| n == 5) {
                Some(ReceiveError::Revoked) => {
                    let ended = storage.invalidate(&k, TRIES, &mut budget());
                    assert!(ended.is_ok(), "premise: the key's attempt is revoked");
                }
                Some(_) => storage.close(),
                None => {}
            }
            piece
        });
        let offered = fill.lend_offer(&mut dev.volume, &mut offer, &mut ample_io());
        settle(&mut dev.volume, &dev.control);
        let commands = super::volume_fixture::writes(&dev.control) - before;
        let offered = offered.map_err(|(taken, _, refusal)| (taken, refusal));
        drop(offer);
        let Some(refusal) = stop else {
            assert_eq!((offered, commands), (Ok(SIXTEEN.2), 2));
            for (range, checksum) in cut(SIXTEEN.0, first).iter().zip(stated) {
                assert!(fill.verified(range.start as u64, checksum));
            }
            pumped(&mut dev, &mut fill);
            let built = record_bytes(&storage, k, fill.id(), dev.volume.session(), &[], &payload);
            assert!(
                extent(&storage, &dev.control, locator) == built,
                "the extent holds the record the header encoder builds"
            );
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap();
            assert!(dev.read(&lease) == payload);
            drop((lease, packets));
            retire_all(&storage, &[k]);
            continue;
        };
        assert_eq!(
            (offered, commands),
            (Err((5, refusal)), 0),
            "the sixth piece and those behind it stay with the caller and no command of the fill leaves"
        );
        fill.abort();
        let mut out = Vec::with_capacity(16);
        let _ = dev.volume.poll_storage(0, &mut out);
        assert!(packets.iter().all(|packet| !packet.device_held()));
    }
}

#[test]
fn a_drive_lost_ahead_of_an_offer_s_sixth_piece_refuses_the_sixteenth_that_ends_the_segment_and_sends_no_command()
 {
    let (storage, buffers) = sixteen_chunk_storage();
    let mut dev = Device::granting(&storage, &buffers, (SIXTEEN.1, 8));
    dev.volume.lend_ahead(true);
    let payload = bytes(SIXTEEN.0, 34);
    let mut fill = reserve(&storage, &key(1), 0, SIXTEEN.0).unwrap();
    let first = fill.lends(&dev.volume).unwrap();
    let before = super::volume_fixture::writes(&dev.control);
    let (packets, pieces) = frames(&buffers, &payload, first, AROUND);
    let control = dev.control.clone();
    let mut offer = pieces.into_iter().enumerate().map(|(n, piece)| {
        if n == 5 {
            control.set_gone();
        }
        piece
    });
    let offered = fill.lend_offer(&mut dev.volume, &mut offer, &mut ample_io());
    let (taken, piece, refusal) = offered.unwrap_err();
    assert_eq!(
        (
            taken,
            refusal,
            super::volume_fixture::writes(&dev.control) - before
        ),
        (15, ReceiveError::Lost, 0),
        "the piece that ends the first segment is refused and no command of the fill leaves"
    );
    assert!(packets[..15].iter().all(|packet| packet.device_held()));
    drop((piece, offer));
    assert!(packets[15..].iter().all(|packet| !packet.device_held()));
    fill.abort();
}

#[test]
fn an_offer_copies_from_an_unaligned_or_a_foreign_piece_to_its_segment_s_end_and_lends_the_pieces_ahead_in_place()
 {
    let (storage, buffers) = sixteen_chunk_storage();
    let other = arena_with(2, 1);
    let mut dev = Device::granting(&storage, &buffers, (SIXTEEN.1, 8));
    dev.volume.lend_ahead(true);
    let payload = bytes(SIXTEEN.0, 35);
    let crc = Crc32c::detect();
    let k = key(1);
    let mut fill = reserve(&storage, &k, 0, SIXTEEN.0).unwrap();
    let locator = locator_of(&storage, &fill);
    let first = fill.lends(&dev.volume).unwrap();
    let fragments = cut(SIXTEEN.0, first);
    let (mut packets, mut pieces) = frames(&buffers, &payload, first, AROUND);
    for (n, from, at) in [(5, &buffers, IO_UNIT + 8), (20, &other, IO_UNIT)] {
        let fragment = &payload[fragments[n].clone()];
        let mut packet = from.acquire(super::device::PoolKind::ReadResponse).unwrap();
        packet.bytes_mut()[at..at + fragment.len()].copy_from_slice(fragment);
        let source = packet.source(at..at + fragment.len()).unwrap();
        pieces[n] = (source.hold().unwrap(), crc.checksum(fragment));
        packets[n] = packet;
    }
    let stated: Vec<u32> = pieces.iter().map(|(_, checksum)| *checksum).collect();
    let copied: usize = (5..16).chain(20..32).map(|n| fragments[n].len()).sum();
    let (lent, lists) = (super::writable::LENT.get(), dev.volume.report());
    let offered = fill.lend_offer(&mut dev.volume, &mut pieces.into_iter(), &mut ample_io());
    assert_eq!(
        offered.map_err(|(taken, _, refusal)| (taken, refusal)),
        Ok(SIXTEEN.2)
    );
    settle(&mut dev.volume, &dev.control);
    let (after, listed) = (super::writable::LENT.get(), dev.volume.report());
    assert_eq!(
        (after.0 - lent.0, after.1 - lent.1),
        (copied, 9),
        "the bytes copied and the pieces lent in place"
    );
    assert_eq!(
        (
            listed.write_lists - lists.write_lists,
            listed.write_lists_copied - lists.write_lists_copied
        ),
        (2, 0),
        "each command carries its segment's lent pieces"
    );
    for (range, checksum) in fragments.iter().zip(stated) {
        assert!(fill.verified(range.start as u64, checksum));
    }
    pumped(&mut dev, &mut fill);
    let built = record_bytes(&storage, k, fill.id(), dev.volume.session(), &[], &payload);
    assert!(extent(&storage, &dev.control, locator) == built);
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert!(dev.read(&lease) == payload);
    drop((lease, packets));
    retire_all(&storage, &[k]);
}

/// `sixteen_begun` lends the first piece of the `SIXTEEN.0`-byte fill under `key(1)` and returns an iterator over the remaining pieces.
#[allow(clippy::type_complexity)]
fn sixteen_begun<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::device::BufferArena<TestPlatform>,
    seed: u64,
    len: usize,
) -> (
    Device<'s, 'a>,
    WritableFill<'s, 'a, TestPlatform>,
    Vec<u8>,
    Vec<super::device::Buffer<'a>>,
    std::vec::IntoIter<(super::device::NicHold<'a>, u32)>,
) {
    let mut dev = Device::granting(storage, buffers, (SIXTEEN.1, 8));
    dev.volume.lend_ahead(true);
    let payload = bytes(len, seed);
    let mut fill = reserve(storage, &key(1), 0, len).unwrap();
    let first = fill.lends(&dev.volume).unwrap();
    let (packets, pieces) = frames(buffers, &payload, first, AROUND);
    let mut pieces = pieces.into_iter();
    let (piece, checksum) = pieces.next().unwrap();
    let lent = fill.lend(&mut dev.volume, piece, checksum, &mut ample_io());
    assert!(lent.is_ok(), "premise: the first piece is lent alone");
    (dev, fill, payload, packets, pieces)
}

fn write_lens_behind(control: &SimControl, mark: u64) -> Vec<u32> {
    let events = control.events();
    let evicted = control.logged() - events.len() as u64;
    let behind = events.iter().skip((mark - evicted) as usize);
    behind
        .filter_map(|event| match *event {
            Event::Submitted(token, Operation::Write) => control.submitted_write_len(token),
            _ => None,
        })
        .collect()
}

fn sixteen_commands(len: usize) -> [u32; 2] {
    let record = header_bytes(len as u64, CHUNK) as usize + len;
    let units = record.next_multiple_of(IO_UNIT) as u32;
    [units - SIXTEEN.1, SIXTEEN.1]
}

fn sixteen_stored<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    mut dev: Device<'s, 'a>,
    mut fill: WritableFill<'s, 'a, TestPlatform>,
    payload: &[u8],
) {
    let crc = Crc32c::detect();
    let locator = locator_of(storage, &fill);
    let first = fill.lends(&dev.volume).unwrap();
    for range in cut(payload.len(), first) {
        let checksum = crc.checksum(&payload[range.clone()]);
        assert!(fill.verified(range.start as u64, checksum));
    }
    pumped(&mut dev, &mut fill);
    let k = key(1);
    let built = record_bytes(storage, k, fill.id(), dev.volume.session(), &[], payload);
    assert!(extent(storage, &dev.control, locator) == built);
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert!(dev.read(&lease) == payload);
    drop(lease);
    retire_all(storage, &[k]);
}

#[test]
fn an_offered_body_of_two_commands_sends_none_into_one_place_and_both_behind_the_next_end() {
    let (storage, buffers) = sixteen_chunk_storage();
    let (mut dev, mut fill, payload, packets, mut pieces) =
        sixteen_begun(&storage, &buffers, 36, SIXTEEN.0);
    let mut small = reserve(&storage, &key(2), 0, SMALL).unwrap();
    let taken = small.receive(&mut dev.volume, &bytes(SMALL, 9), &mut ample_io());
    assert_eq!(taken, Ok(SMALL));
    dev.volume.bound_open_writes(2);
    assert_eq!(dev.volume.write_room(), 1, "premise: one place is free");
    let mark = dev.control.logged();
    let offered = fill.lend_offer(&mut dev.volume, &mut pieces, &mut ample_io());
    assert_eq!(
        offered.map_err(|(taken, _, refusal)| (taken, refusal)),
        Ok(31)
    );
    assert_eq!(
        (fill.submit_refused(), write_lens_behind(&dev.control, mark)),
        (true, vec![])
    );
    settle(&mut dev.volume, &dev.control);
    assert_eq!(fill.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
    assert_eq!(
        write_lens_behind(&dev.control, mark),
        sixteen_commands(SIXTEEN.0),
        "the header segment's command is the last"
    );
    small.abort();
    settle(&mut dev.volume, &dev.control);
    sixteen_stored(&storage, dev, fill, &payload);
    drop(packets);
}

#[test]
fn a_run_that_reaches_a_two_command_body_s_end_lends_every_piece_and_then_sends_the_second_segment_first()
 {
    let (storage, buffers) = sixteen_chunk_storage();
    let (mut dev, mut fill, payload, packets, mut pieces) =
        sixteen_begun(&storage, &buffers, 36, SIXTEEN.0);
    let mark = dev.control.logged();
    let before = super::volume_fixture::writes(&dev.control);
    let rings = dev.control.rung().len();
    let lent = super::writable::LENT.get().1;
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (control, log) = (dev.control.clone(), seen.clone());
    dev.control.at_loss_query(Some(std::rc::Rc::new(move || {
        let writes = super::volume_fixture::writes(&control) - before;
        (log.borrow_mut()).push((writes, super::writable::LENT.get().1 - lent));
    })));
    let offered = fill.lend_offer(&mut dev.volume, &mut pieces, &mut ample_io());
    dev.control.at_loss_query(None);
    assert_eq!(
        offered.map_err(|(taken, _, refusal)| (taken, refusal)),
        Ok(31)
    );
    let first_behind = seen.borrow().iter().find(|seen| seen.0 == 1).copied();
    assert_eq!(
        first_behind,
        Some((1, 31)),
        "the first read of the drive's loss behind one accepted write finds every piece lent"
    );
    let rung: Vec<usize> = dev.control.rung()[rings..]
        .iter()
        .map(|writes| writes - before)
        .collect();
    assert_eq!(rung, [2], "one ring behind the two commands");
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        write_lens_behind(&dev.control, mark),
        sixteen_commands(SIXTEEN.0),
        "the header segment's command is the last"
    );
    sixteen_stored(&storage, dev, fill, &payload);
    drop(packets);
}

#[test]
fn a_second_segment_refused_its_submit_stays_staged_behind_the_first_segment_s_lends_and_leaves_ahead_of_the_header()
 {
    let (storage, buffers) = sixteen_chunk_storage();
    let (mut dev, mut fill, payload, packets, mut pieces) =
        sixteen_begun(&storage, &buffers, 37, SIXTEEN.0);
    let mark = dev.control.logged();
    let before = super::volume_fixture::writes(&dev.control);
    let mut none = WorkBudget::with_io(0, 0, usize::MAX);
    let offered = fill.lend_offer(&mut dev.volume, &mut pieces, &mut none);
    assert_eq!(
        (
            offered.map_err(|(taken, _, refusal)| (taken, refusal)),
            fill.submit_refused(),
            super::volume_fixture::writes(&dev.control) - before
        ),
        (Ok(31), true, 0),
        "every piece is lent and no command left"
    );
    let mut one = WorkBudget::with_io(0, 1, usize::MAX);
    let retried = fill.receive(&mut dev.volume, &[], &mut one);
    assert!(
        matches!(retried, Err(ReceiveError::Budget(_))),
        "{retried:?}"
    );
    assert_eq!(
        write_lens_behind(&dev.control, mark),
        Vec::<u32>::new(),
        "a retry that pays for one command sends neither segment's"
    );
    let mut two = WorkBudget::with_io(0, 2, usize::MAX);
    assert_eq!(fill.receive(&mut dev.volume, &[], &mut two), Ok(0));
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        write_lens_behind(&dev.control, mark),
        sixteen_commands(SIXTEEN.0)
    );
    sixteen_stored(&storage, dev, fill, &payload);
    drop(packets);
}

#[test]
fn a_two_command_body_whose_last_run_ends_short_of_its_end_keeps_the_order_of_its_pieces_and_one_ring()
 {
    let whole = 31 * CHUNK as usize - 236;
    assert_eq!(
        header_bytes(whole as u64, CHUNK) as usize + whole,
        31 * CHUNK as usize,
        "premise: the second body's record ends at a chunk's end"
    );
    for len in [SIXTEEN.0, whole] {
        let (storage, buffers) = sixteen_chunk_storage();
        let (mut dev, mut fill, payload, packets, mut pieces) =
            sixteen_begun(&storage, &buffers, 38, len);
        let mark = dev.control.logged();
        let before = super::volume_fixture::writes(&dev.control);
        let rings = dev.control.rung().len();
        let mut short = pieces.by_ref().take(20);
        let offered = fill.lend_offer(&mut dev.volume, &mut short, &mut ample_io());
        assert_eq!(
            (
                offered.map_err(|(taken, _, refusal)| (taken, refusal)),
                super::volume_fixture::writes(&dev.control) - before
            ),
            (Ok(20), 0),
            "{len} bytes: the run ends short of the record and sends nothing"
        );
        let offered = fill.lend_offer(&mut dev.volume, &mut pieces, &mut ample_io());
        assert_eq!(
            offered.map_err(|(taken, _, refusal)| (taken, refusal)),
            Ok(cut(len, fill.lends(&dev.volume).unwrap()).len() - 21)
        );
        let rung: Vec<usize> = dev.control.rung()[rings..]
            .iter()
            .map(|writes| writes - before)
            .collect();
        assert_eq!(rung, [2], "one ring behind the two commands of one flush");
        settle(&mut dev.volume, &dev.control);
        assert_eq!(write_lens_behind(&dev.control, mark), sixteen_commands(len));
        sixteen_stored(&storage, dev, fill, &payload);
        drop(packets);
    }
}

#[test]
fn an_offer_shorter_than_a_two_command_body_s_rest_lends_each_piece_before_it_pulls_the_next() {
    let (storage, buffers) = sixteen_chunk_storage();
    let (mut dev, mut fill, payload, packets, mut pieces) =
        sixteen_begun(&storage, &buffers, 43, SIXTEEN.0);
    let lent = super::writable::LENT.get().1;
    let mut seen = Vec::new();
    let mut four =
        (pieces.by_ref().take(4)).inspect(|_| seen.push(super::writable::LENT.get().1 - lent));
    let offered = fill.lend_offer(&mut dev.volume, &mut four, &mut ample_io());
    assert_eq!(
        (
            offered.map_err(|(taken, _, refusal)| (taken, refusal)),
            seen
        ),
        (Ok(4), vec![0, 1, 1, 1]),
        "the offer's first piece is lent ahead of the second's pull, and the segment's loop counts its three pieces at its end"
    );
    let mark = dev.control.logged();
    let offered = fill.lend_offer(&mut dev.volume, &mut pieces, &mut ample_io());
    assert_eq!(
        offered.map_err(|(taken, _, refusal)| (taken, refusal)),
        Ok(27)
    );
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        write_lens_behind(&dev.control, mark),
        sixteen_commands(SIXTEEN.0)
    );
    sixteen_stored(&storage, dev, fill, &payload);
    drop(packets);
}

#[test]
fn an_offer_of_unstated_length_that_ends_inside_the_second_segment_lends_its_pieces_in_order() {
    let (storage, buffers) = sixteen_chunk_storage();
    let (mut dev, mut fill, payload, packets, mut pieces) =
        sixteen_begun(&storage, &buffers, 44, SIXTEEN.0);
    let mark = dev.control.logged();
    let before = super::volume_fixture::writes(&dev.control);
    let lent = super::writable::LENT.get().1;
    let mut left = 20;
    let mut short = std::iter::from_fn(|| {
        left -= usize::from(left > 0);
        (left > 0).then(|| pieces.next()).flatten()
    });
    assert_eq!(
        short.size_hint(),
        (0, None),
        "premise: the offer states no length"
    );
    let offered = fill.lend_offer(&mut dev.volume, &mut short, &mut ample_io());
    assert_eq!(
        (
            offered.map_err(|(taken, _, refusal)| (taken, refusal)),
            super::writable::LENT.get().1 - lent,
            super::volume_fixture::writes(&dev.control) - before
        ),
        (Ok(19), 19, 0),
        "fifteen pieces of the first segment and four of the second are lent, and no command left"
    );
    let offered = fill.lend_offer(&mut dev.volume, &mut pieces, &mut ample_io());
    assert_eq!(
        offered.map_err(|(taken, _, refusal)| (taken, refusal)),
        Ok(12)
    );
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        write_lens_behind(&dev.control, mark),
        sixteen_commands(SIXTEEN.0)
    );
    sixteen_stored(&storage, dev, fill, &payload);
    drop(packets);
}

#[test]
fn a_revocation_or_a_cutoff_while_a_body_s_last_run_is_pulled_sends_no_command_and_refuses_the_piece_in_hand()
 {
    for stop in [ReceiveError::Revoked, ReceiveError::Closed] {
        let (storage, buffers) = sixteen_chunk_storage();
        let (mut dev, mut fill, _, packets, pieces) =
            sixteen_begun(&storage, &buffers, 41, SIXTEEN.0);
        let before = super::volume_fixture::writes(&dev.control);
        let mut offer = pieces.enumerate().map(|(n, piece)| {
            match (n == 20, stop) {
                (true, ReceiveError::Revoked) => {
                    let ended = storage.invalidate(&key(1), TRIES, &mut budget());
                    assert!(ended.is_ok(), "premise: the key's attempt is revoked");
                }
                (true, _) => storage.close(),
                (false, _) => {}
            }
            piece
        });
        let offered = fill.lend_offer(&mut dev.volume, &mut offer, &mut ample_io());
        settle(&mut dev.volume, &dev.control);
        assert_eq!(
            (
                offered.map_err(|(taken, _, refusal)| (taken, refusal)),
                super::volume_fixture::writes(&dev.control) - before
            ),
            (Err((20, stop)), 0),
            "the pieces ahead are taken and no command of the fill leaves"
        );
        drop(offer);
        fill.abort();
        let mut out = Vec::with_capacity(16);
        let _ = dev.volume.poll_storage(0, &mut out);
        assert!(packets.iter().all(|packet| !packet.device_held()));
    }
}

#[test]
fn a_body_whose_first_or_last_frame_another_reference_holds_keeps_the_order_of_its_pieces() {
    for end in [0, SIXTEEN.2 - 1] {
        let (storage, buffers) = sixteen_chunk_storage();
        let (mut dev, mut fill, payload, packets, mut pieces) =
            sixteen_begun(&storage, &buffers, 42, SIXTEEN.0);
        let held = packets[end].source(IO_UNIT..2 * IO_UNIT).unwrap();
        let other = held.hold().unwrap();
        let mark = dev.control.logged();
        let before = super::volume_fixture::writes(&dev.control);
        let rings = dev.control.rung().len();
        let offered = fill.lend_offer(&mut dev.volume, &mut pieces, &mut ample_io());
        assert_eq!(
            offered.map_err(|(taken, _, refusal)| (taken, refusal)),
            Ok(31)
        );
        let rung: Vec<usize> = dev.control.rung()[rings..]
            .iter()
            .map(|writes| writes - before)
            .collect();
        assert_eq!(
            rung,
            [2],
            "frame {end} held: both commands leave in the last flush"
        );
        settle(&mut dev.volume, &dev.control);
        assert_eq!(
            write_lens_behind(&dev.control, mark),
            sixteen_commands(SIXTEEN.0)
        );
        drop(other);
        sixteen_stored(&storage, dev, fill, &payload);
        drop(packets);
    }
}

#[test]
fn a_piece_of_another_arena_at_the_first_a_middle_or_the_last_place_of_a_run_is_copied_and_the_pieces_ahead_stay_lent()
 {
    // (whether the first piece is lent alone, so that the rest takes the second segment first; the foreign piece)
    let rows = [
        (false, 17),
        (false, 23),
        (false, 30),
        (true, 16),
        (true, 24),
        (true, SIXTEEN.2 - 1),
    ];
    for (alone, n) in rows {
        let (storage, buffers) = sixteen_chunk_storage();
        let other = arena_with(SIXTEEN.2 as u32, 1);
        let mut dev = Device::granting(&storage, &buffers, (SIXTEEN.1, 8));
        dev.volume.lend_ahead(true);
        let payload = bytes(SIXTEEN.0, 44);
        let mut fill = reserve(&storage, &key(1), 0, SIXTEEN.0).unwrap();
        let first = fill.lends(&dev.volume).unwrap();
        let fragments = cut(SIXTEEN.0, first);
        let (mut packets, mut pieces) = frames(&buffers, &payload, first, AROUND);
        let (mut foreign, mut elsewhere) = frames(&other, &payload, first, AROUND);
        packets[n] = foreign.swap_remove(n);
        pieces[n] = elsewhere.swap_remove(n);
        drop((foreign, elsewhere));
        let mut pieces = pieces.into_iter();
        let (lent, before) = (
            super::writable::LENT.get(),
            super::volume_fixture::writes(&dev.control),
        );
        if alone {
            let (piece, checksum) = pieces.next().unwrap();
            let one = fill.lend(&mut dev.volume, piece, checksum, &mut ample_io());
            assert!(one.is_ok(), "premise: the first piece is lent alone");
        }
        let rings = dev.control.rung().len();
        let offered = fill.lend_offer(&mut dev.volume, &mut pieces, &mut ample_io());
        assert_eq!(
            offered.map_err(|(taken, _, refusal)| (taken, refusal)),
            Ok(SIXTEEN.2 - usize::from(alone)),
            "piece {n}, first piece alone: {alone}"
        );
        let after = super::writable::LENT.get();
        // A piece copied where its segment's run is empty goes ahead of the list in the segment's buffer, and the pieces behind it are lent.
        let (copied, in_place): (usize, usize) = match n {
            16 => (fragments[n].len(), SIXTEEN.2 - 1),
            _ => (fragments[n..].iter().map(|range| range.len()).sum(), n),
        };
        assert_eq!(
            (after.0 - lent.0, after.1 - lent.1),
            (copied, in_place),
            "piece {n}, first piece alone: {alone}: the bytes copied and the pieces lent in place"
        );
        let rung: Vec<usize> = dev.control.rung()[rings..]
            .iter()
            .map(|writes| writes - before)
            .collect();
        assert_eq!(
            rung,
            [2],
            "piece {n}, first piece alone: {alone}: both commands leave in the last flush"
        );
        settle(&mut dev.volume, &dev.control);
        sixteen_stored(&storage, dev, fill, &payload);
        drop(packets);
    }
}

#[test]
fn a_second_segment_the_drive_refuses_once_leaves_ahead_of_the_header_at_the_next_receive() {
    let (storage, buffers) = sixteen_chunk_storage();
    let (mut dev, mut fill, payload, packets, mut pieces) =
        sixteen_begun(&storage, &buffers, 39, SIXTEEN.0);
    let mark = dev.control.logged();
    let before = super::volume_fixture::writes(&dev.control);
    let rings = dev.control.rung().len();
    dev.control.refuse_next(queue_full());
    let offered = fill.lend_offer(&mut dev.volume, &mut pieces, &mut ample_io());
    assert_eq!(
        (
            offered.map_err(|(taken, _, refusal)| (taken, refusal)),
            fill.submit_refused()
        ),
        (Ok(31), true)
    );
    assert_eq!(fill.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
    let rung: Vec<usize> = dev.control.rung()[rings..]
        .iter()
        .map(|writes| writes - before)
        .collect();
    assert_eq!(
        rung,
        [2],
        "one ring behind the two commands of the last flush"
    );
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        write_lens_behind(&dev.control, mark),
        sixteen_commands(SIXTEEN.0)
    );
    sixteen_stored(&storage, dev, fill, &payload);
    drop(packets);
}

#[test]
fn a_second_segment_sent_first_behind_a_counted_piece_and_a_copied_chunk_is_counted_from_the_third_chunk()
 {
    let (storage, buffers) = sixteen_chunk_storage();
    let (mut dev, mut fill, payload, packets, mut pieces) =
        sixteen_begun(&storage, &buffers, 40, SIXTEEN.0);
    let crc = Crc32c::detect();
    let k = key(1);
    let locator = locator_of(&storage, &fill);
    let first = fill.lends(&dev.volume).unwrap();
    let fragments = cut(SIXTEEN.0, first);
    assert!(fill.verified(0, crc.checksum(&payload[fragments[0].clone()])));
    let copied = &payload[fragments[1].clone()];
    let received = fill.receive(&mut dev.volume, copied, &mut ample_io());
    assert_eq!(
        received,
        Ok(copied.len()),
        "premise: the second chunk is copied"
    );
    drop(pieces.next());
    let before = super::volume_fixture::writes(&dev.control);
    let rings = dev.control.rung().len();
    let offered = fill.lend_offer(&mut dev.volume, &mut pieces, &mut ample_io());
    assert_eq!(
        offered.map_err(|(taken, _, refusal)| (taken, refusal)),
        Ok(30)
    );
    let rung: Vec<usize> = dev.control.rung()[rings..]
        .iter()
        .map(|writes| writes - before)
        .collect();
    assert_eq!(rung, [2], "premise: both commands left");
    for range in &fragments[2..] {
        let checksum = crc.checksum(&payload[range.clone()]);
        assert!(fill.verified(range.start as u64, checksum));
    }
    pumped(&mut dev, &mut fill);
    let built = record_bytes(&storage, k, fill.id(), dev.volume.session(), &[], &payload);
    assert!(extent(&storage, &dev.control, locator) == built);
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert!(dev.read(&lease) == payload);
    drop((lease, packets));
    retire_all(&storage, &[k]);
}

/// A submit the device refuses at a segment's end ends a verified input there: the call returns the bytes before the segment end, and the bytes after it, which the input's crc32c also covers, then arrive through `receive`.
/// The device still holds the record the header encoder builds, both when the bytes the call took are the longer part of the input and when they are the shorter.
#[test]
fn a_verified_input_ended_by_a_refused_submit_stores_the_record_the_encoder_builds() {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let len = 2 * BUFFER as usize + 6000;
    // The second segment's end: the first that submits a command as the fill reaches it.
    let end = first_chunk_end(len) + 3 * CHUNK as usize;
    let cuts = [(4000, 2000), (2000, 4000), (1000, 2000)];
    let roads = cuts
        .into_iter()
        .flat_map(|cut| (0..3).map(move |road| (cut, road)));
    for (n, ((before, after), road)) in roads.enumerate() {
        let k = key(n as u8 + 1);
        let payload = bytes(len, 60 + n as u64);
        let mut fill = reserve(&storage, &k, 0, len).unwrap();
        receive_plain(&mut dev, &mut fill, &payload[..end - before]);
        settle(&mut dev.volume, &dev.control);
        dev.control.refuse_next(queue_full());
        let input = &payload[end - before..end + after];
        assert_eq!(
            fill.receive_verified(&mut dev.volume, input, whole(input), &mut ample_io()),
            Ok(before),
            "the refused submit ends the call at the segment end"
        );
        let mut at = end;
        if road > 0 {
            settle(&mut dev.volume, &dev.control);
            let part = Part {
                taken: before,
                ..whole(input)
            };
            let mut rest = input[before..].to_vec();
            rest[after - 1] ^= u8::from(road == 2);
            let taken = fill.receive_verified(&mut dev.volume, &rest, part, &mut ample_io());
            if road == 2 {
                assert_eq!(taken, Err(ReceiveError::Refuted), "{before} then {after}");
                settle(&mut dev.volume, &dev.control);
                fill.abort();
                service(&storage);
                continue;
            }
            assert_eq!(taken, Ok(after), "{before} then {after}");
            at += after;
        }
        super::volume_fixture::receive_all(
            &mut fill,
            &mut dev.volume,
            &dev.control,
            &payload[at..],
            BUFFER as usize,
        );
        settle(&mut dev.volume, &dev.control);
        assert_eq!(
            first_difference_from_the_encoded_record(&storage, &dev, &fill, k, &payload),
            None,
            "{before} bytes taken, {after} left"
        );
        drop(
            fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap(),
        );
        retire_all(&storage, &[k]);
    }
}

#[test]
fn a_fragment_is_held_to_its_checksum_wherever_its_parts_and_the_record_s_chunks_end() {
    let len = 2 * BUFFER as usize + 6000;
    let (cut, chunk) = (first_chunk_end(len), CHUNK as usize);
    let rows: [(usize, &[usize]); 9] = [
        (0, &[1000]),
        (cut - 500, &[1000]),
        (cut - 500, &[500, 500]),
        (cut - 6000, &[416, 7776]),
        (cut - 6000, &[7776, 416]),
        (cut - 100, &[4096, 4095, 1]),
        (cut + chunk - 2000, &[1, 1, 8190]),
        (len - 1000, &[1000]),
        (len - 5000, &[2000, 3000]),
    ];
    for (row, (start, parts)) in rows.into_iter().enumerate() {
        for changed in std::iter::once(None).chain((0..parts.len()).map(Some)) {
            let said = format!("{parts:?} from {start}, part {changed:?} changed");
            let storage = wide(2, 8);
            let buffers = arena();
            let mut dev = Device::new(&storage, &buffers);
            let k = key(1);
            let payload = bytes(len, 80 + row as u64);
            let mut fill = reserve(&storage, &k, 0, len).unwrap();
            let locator = locator_of(&storage, &fill);
            let fresh = extent(&storage, &dev.control, locator);
            receive_plain(&mut dev, &mut fill, &payload[..start]);
            let total: usize = parts.iter().sum();
            let checksum = Crc32c::detect().checksum(&payload[start..start + total]);
            let mut taken = 0;
            let mut ends = Vec::new();
            for (n, &count) in parts.iter().enumerate() {
                settle(&mut dev.volume, &dev.control);
                let mut input = payload[start + taken..][..count].to_vec();
                input[count / 2] ^= u8::from(changed == Some(n));
                let part = Part {
                    checksum,
                    taken,
                    behind: total - taken - count,
                };
                ends.push(fill.receive_verified(&mut dev.volume, &input, part, &mut ample_io()));
                taken += count;
            }
            let mut expected: Vec<_> = parts.iter().map(|&count| Ok(count)).collect();
            if changed.is_some() {
                expected[parts.len() - 1] = Err(ReceiveError::Refuted);
            }
            assert_eq!(ends, expected, "{said}");
            if changed.is_some() {
                assert_eq!(
                    fill.receive(&mut dev.volume, &payload[start + total..], &mut ample_io()),
                    Err(ReceiveError::Refuted),
                    "{said}"
                );
                settle(&mut dev.volume, &dev.control);
                let stored = extent(&storage, &dev.control, locator);
                assert!(stored[..IO_UNIT] == fresh[..IO_UNIT], "{said}: no header");
                assert_eq!(
                    fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                        .err(),
                    Some(FillPublishError::Incomplete),
                    "{said}"
                );
                settle(&mut dev.volume, &dev.control);
                continue;
            }
            receive_plain(&mut dev, &mut fill, &payload[start + total..]);
            settle(&mut dev.volume, &dev.control);
            let session = dev.volume.session();
            let built = record_bytes(&storage, k, fill.id(), session, &[], &payload);
            assert!(extent(&storage, &dev.control, locator) == built, "{said}");
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap();
            assert!(dev.read(&lease) == payload, "{said}");
        }
    }
}

/// A verified input under the crc32c of other bytes never reads back as the bytes the fill took.
/// The input's shorter part ends the first chunk and is folded as it is copied; its longer part begins the second chunk, whose checksum the fill derives from the input's.
/// A debug build stops at the fill's assertion, which compares that derived part with a fold of its bytes.
/// A release build stores the record, and a read hands off the first chunk and refuses the second.
#[test]
fn a_verified_input_under_another_checksum_is_refused_by_the_assertion_or_by_the_read() {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let len = 2 * BUFFER as usize + 6000;
    let cut = first_chunk_end(len);
    let payload = bytes(len, 70);
    let mut fill = reserve(&storage, &key(1), 0, len).unwrap();
    receive_plain(&mut dev, &mut fill, &payload[..cut - 2000]);
    settle(&mut dev.volume, &dev.control);
    let input = &payload[cut - 2000..cut + 6000];
    let mut other = whole(input);
    other.checksum ^= 1;
    let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_eq!(
            fill.receive_verified(&mut dev.volume, input, other, &mut ample_io()),
            Ok(input.len())
        );
        super::volume_fixture::receive_all(
            &mut fill,
            &mut dev.volume,
            &dev.control,
            &payload[cut + 6000..],
            BUFFER as usize,
        );
        settle(&mut dev.volume, &dev.control);
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        super::volume_fixture::read_back(&mut dev.volume, &dev.control, &lease)
    }));
    assert_eq!(
        read.is_err(),
        cfg!(debug_assertions),
        "a debug build stops the call and a release build stores the record"
    );
    match read {
        Err(panic) => {
            let message = panic.downcast_ref::<String>().expect("a panic message");
            assert!(
                message.contains("a checksum of other bytes than the input's"),
                "{message}"
            );
        }
        Ok(delivered) => {
            assert_eq!(
                delivered.status,
                super::ReadStatus::ChunkMismatch { index: 1 }
            );
            assert!(delivered.bytes == payload[..cut], "the first chunk alone");
        }
    }
}

/// A-3: a record whose units fit one buffer and one maximum transfer is
/// written by exactly one command, counted by the volume and the device; a
/// record of three segments is written by three commands that tile its
/// extent once from its start, and the one holding the header comes last.
#[test]
fn one_buffer_is_one_write_and_a_longer_record_submits_its_header_last() {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let mut fill = reserve(&storage, &key(1), 4, 100).unwrap();
    let before = (
        dev.volume.report().writes_submitted,
        super::volume_fixture::writes(&dev.control),
    );
    assert_eq!(
        fill.receive(&mut dev.volume, &bytes(104, 1), &mut ample_io()),
        Ok(104)
    );
    assert_eq!(dev.volume.report().writes_submitted, before.0 + 1);
    assert_eq!(super::volume_fixture::writes(&dev.control), before.1 + 1);
    settle(&mut dev.volume, &dev.control);
    drop(
        fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap(),
    );

    let len = 2 * BUFFER as usize + 1000;
    let payload = bytes(len, 2);
    let mut fill = reserve(&storage, &key(2), 16, len - 16).unwrap();
    let locator = locator_of(&storage, &fill);
    assert_eq!(locator.len_units(), 9);
    place(&storage, &dev.control, locator, &vec![0xEE; 9 * IO_UNIT]);
    let tokens = write_tokens(&dev.control).len();
    for piece in payload.chunks(5000) {
        assert_eq!(
            fill.receive(&mut dev.volume, piece, &mut ample_io()),
            Ok(piece.len())
        );
    }
    let submitted = &write_tokens(&dev.control)[tokens..];
    assert_eq!(submitted.len(), 3);
    let buffer = BUFFER as usize;
    assert_eq!(
        landed(&storage, &dev.control, locator, submitted),
        [
            (buffer, buffer),
            (2 * buffer, 9 * IO_UNIT - 2 * buffer),
            (0, buffer)
        ]
    );
    settle(&mut dev.volume, &dev.control);
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert_eq!(dev.read(&lease), payload);
}

/// `s4n-header-after-payload`, `s4n-command-split-and-staging`: under
/// one-byte receives each later segment submits in the call that fills it,
/// so the fill holds at most its first buffer and the one being filled; the
/// command holding the header is submitted only by the call that takes the
/// last payload byte, after every other segment, and the header it carries
/// verifies with a checksum for every chunk.
#[test]
fn the_header_submits_after_the_last_payload_byte_under_fragmented_receives() {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let len = 2 * BUFFER as usize + 3000;
    let payload = bytes(len, 3);
    let mut fill = reserve(&storage, &key(1), 7, len - 7).unwrap();
    let locator = locator_of(&storage, &fill);
    place(
        &storage,
        &dev.control,
        locator,
        &vec![0xEE; locator.len_units() as usize * IO_UNIT],
    );
    let tokens = write_tokens(&dev.control).len();
    for (at, byte) in payload.iter().enumerate() {
        assert_eq!(
            fill.receive(&mut dev.volume, std::slice::from_ref(byte), &mut ample_io()),
            Ok(1)
        );
        let submitted = write_tokens(&dev.control).len() - tokens;
        let expected = if at + 1 == len {
            3
        } else {
            usize::from(at + 1 + header_bytes(len as u64, CHUNK) as usize >= 2 * BUFFER as usize)
        };
        assert_eq!(submitted, expected, "byte {at}");
    }
    let submitted = &write_tokens(&dev.control)[tokens..];
    assert_eq!(submitted.len(), 3);
    let spans = landed(&storage, &dev.control, locator, submitted);
    assert_eq!(spans[2].0, 0, "the header's command comes last");
    let bytes_on_device = extent(&storage, &dev.control, locator);
    let expected = ExpectedHeader {
        position: ExtentPosition::FIRST,
        identity: RecordIdentity {
            key: key(1),
            allocation: fill.id().record_tag(),
            session: SESSION,
            version: 0,
        },
        reader: SESSION,
        len_units: locator.len_units(),
        lengths: None,
    };
    let crc = Crc32c::detect();
    let verified = verify_header(crc, &storage.record, &bytes_on_device, &expected).unwrap();
    let layout = storage.record.layout(7, (len - 7) as u32);
    let header = layout.header_bytes();
    for index in 0..layout.chunk_count() {
        let range = layout.chunk(index).unwrap();
        let chunk = &bytes_on_device[header + range.start as usize..header + range.end as usize];
        assert_eq!(verified.verify_chunk(crc, index, chunk), Ok(()));
    }
    settle(&mut dev.volume, &dev.control);
    fill.abort();
}

/// With a maximum transfer below the buffer length, every command carries at
/// most one maximum transfer in whole units, the commands tile the record
/// once, and the header's comes last; a record that fits one buffer but not
/// one transfer takes two commands.
#[test]
fn commands_tile_the_record_within_a_max_transfer_below_the_buffer_length() {
    let storage = wide(2, 8);
    let buffers = arena();
    let (volume, control) = attach_with(&storage, &buffers, 8192);
    let mut dev = Device { volume, control };
    for (len, commands) in [(12_000usize, 2usize), (30_000, 4)] {
        let payload = bytes(len, len as u64);
        let k = key(len as u8);
        let mut fill = reserve(&storage, &k, 0, len).unwrap();
        let locator = locator_of(&storage, &fill);
        let extent_len = locator.len_units() as usize * IO_UNIT;
        place(&storage, &dev.control, locator, &vec![0xEE; extent_len]);
        let tokens = write_tokens(&dev.control).len();
        assert_eq!(
            fill.receive(&mut dev.volume, &payload, &mut ample_io()),
            Ok(len)
        );
        let submitted = write_tokens(&dev.control)[tokens..].to_vec();
        assert_eq!(submitted.len(), commands, "len {len}");
        let mut spans = landed(&storage, &dev.control, locator, &submitted);
        assert_eq!(spans.last().unwrap().0, 0, "len {len}");
        assert!(
            spans
                .iter()
                .all(|&(_, span)| span <= 8192 && span.is_multiple_of(IO_UNIT))
        );
        spans.sort_unstable();
        let mut next = 0;
        for (start, span) in spans {
            assert_eq!(start, next, "len {len}");
            next += span;
        }
        assert_eq!(next, extent_len, "len {len}");
        settle(&mut dev.volume, &dev.control);
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert_eq!(dev.read(&lease), payload);
    }
}

/// `s4n-refused-owns-nothing` (receive part): a submit the table refuses
/// leaves its buffer staged, copies nothing past its segment, and leaves the
/// set's submitted units, the table and the slot's count as they were; the
/// next call retries it first, and a refusal there takes no byte.
#[test]
fn a_refused_submit_stays_staged_and_copies_nothing_further() {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let len = 2 * BUFFER as usize;
    let payload = bytes(len, 5);
    let mut fill = reserve(&storage, &key(1), 0, len).unwrap();
    let slot = fill.id().slot_index();
    let first = BUFFER as usize - header_bytes(len as u64, CHUNK) as usize;
    assert_eq!(
        fill.receive(&mut dev.volume, &payload[..first], &mut ample_io()),
        Ok(first)
    );
    let table = dev.volume.table_report();
    dev.control.refuse_next(queue_full());
    // Segment 1 fills and its submit is refused: the call stops there.
    assert_eq!(
        fill.receive(&mut dev.volume, &payload[first..], &mut ample_io()),
        Ok(BUFFER as usize)
    );
    let taken = first + BUFFER as usize;
    assert_eq!(fill.received(), taken as u64);
    assert_eq!(fill.progress(&dev.volume).submitted_units, 0);
    assert_eq!(dev.volume.table_report(), table);
    assert_eq!(dev.volume.report().writes_submitted, 0);
    assert_eq!(refs(&storage, slot), 0);
    // The retry's prepaid command remains spent after refusal.
    dev.control.refuse_next(queue_full());
    let mut turn = ample_io();
    assert_eq!(
        fill.receive(&mut dev.volume, &payload[taken..], &mut turn),
        Err(ReceiveError::TableFull)
    );
    assert_eq!(
        (turn.operations_used(), turn.bytes_used()),
        (1, BUFFER as usize)
    );
    assert_eq!(fill.progress(&dev.volume).outstanding_units, 0);
    assert_eq!(fill.received(), taken as u64);
    assert_eq!(refs(&storage, slot), 0);
    // Then it submits, and the rest follows.
    assert_eq!(
        fill.receive(&mut dev.volume, &payload[taken..], &mut ample_io()),
        Ok(len - taken)
    );
    assert_eq!(refs(&storage, slot), 1);
    settle(&mut dev.volume, &dev.control);
    assert_eq!(refs(&storage, slot), 0);
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert_eq!(dev.read(&lease), payload);
}

/// What one `receive` returned and left: its result, the operations and
/// bytes its own budget spent, the fill's submitted units and the write
/// commands the volume has submitted.
type Received = (Result<usize, ReceiveError>, (usize, usize), u32, u64);

/// One `receive` of `input` under a fresh budget no command exhausts.
fn metered<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    input: &[u8],
) -> Received {
    let mut turn = ample_io();
    let result = fill.receive(&mut dev.volume, input, &mut turn);
    (
        result,
        (turn.operations_used(), turn.bytes_used()),
        fill.progress(&dev.volume).submitted_units,
        dev.volume.report().writes_submitted,
    )
}

/// Stages the one segment of a fill whose record is one I/O unit, then
/// makes three [`metered`] calls: the call that takes the last byte and
/// submits the segment, and two empty calls. With `refuse` the device
/// queue refuses the next submit before each of the first two, so each
/// refusal follows a successful debit. Returns what the three calls left.
///
/// # Panics
///
/// If the record is not one unit, staging submits or spends anything, or
/// the published record reads back other than the payload.
fn one_unit_submit(refuse: bool) -> [Received; 3] {
    const LEN: usize = 1000;
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let payload = bytes(LEN, 5);
    let mut fill = reserve(&storage, &key(1), 0, LEN).unwrap();
    assert_eq!(
        dev.volume.report().writes_submitted,
        0,
        "premise: the volume has submitted no write"
    );
    assert_eq!(
        metered(&mut dev, &mut fill, &payload[..LEN - 1]),
        (Ok(LEN - 1), (0, 0), 0, 0),
        "premise: the segment is staged, not submitted"
    );
    if refuse {
        dev.control.refuse_next(queue_full());
    }
    let last_byte = metered(&mut dev, &mut fill, &payload[LEN - 1..]);
    if refuse {
        dev.control.refuse_next(queue_full());
    }
    let retry = metered(&mut dev, &mut fill, &[]);
    let later = metered(&mut dev, &mut fill, &[]);
    assert_eq!(
        fill.progress(&dev.volume).len_units,
        1,
        "premise: the record is one I/O unit"
    );
    settle(&mut dev.volume, &dev.control);
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .expect("the record publishes");
    assert_eq!(dev.read(&lease), payload, "the record reads back");
    [last_byte, retry, later]
}

/// A device refusal after a successful debit keeps the debit spent: each
/// submit the device refuses, by the call that first finishes the segment
/// and by its retry, leaves one operation and the segment's aligned bytes
/// used on the budget of its own call. The segment stays staged and
/// submits on a later call.
#[test]
fn a_refused_segment_submit_keeps_its_command_and_bytes_spent() {
    let [last_byte, retry, later] = one_unit_submit(true);
    assert_eq!(
        last_byte,
        (Ok(1), (1, IO_UNIT), 0, 0),
        "the refused submit of the call that took the last byte keeps its debit"
    );
    assert_eq!(
        retry,
        (Err(ReceiveError::TableFull), (1, IO_UNIT), 0, 0),
        "the refused retry keeps its debit"
    );
    assert_eq!(
        later,
        (Ok(0), (1, IO_UNIT), 1, 1),
        "the staged segment submits on a later call"
    );
}

/// The same steps with no refusal: the call that takes the last byte
/// submits the segment for one operation and its aligned bytes, and the
/// later calls have nothing to submit and spend nothing.
#[test]
fn an_accepted_segment_submit_spends_one_command_and_its_bytes() {
    let [last_byte, retry, later] = one_unit_submit(false);
    assert_eq!(last_byte, (Ok(1), (1, IO_UNIT), 1, 1));
    let idle = (Ok(0), (0, 0), 1, 1);
    assert_eq!(retry, idle);
    assert_eq!(later, idle);
}

/// `s4n-ready-gate`, `s4n-completed-on-success-only`: publication
/// refuses `Incomplete`, with the index and the shard's sequence unchanged,
/// while the header's command is held, after its completion is dropped, and
/// after a short, torn or failed payload command.
#[test]
fn publication_refuses_incomplete_while_a_write_is_outstanding_or_failed() {
    let storage = wide(8, 8);
    let buffers = arena_with(4, 9);
    let mut dev = Device::new(&storage, &buffers);
    let unchanged = |storage: &Storage<TestPlatform>, k: &Key, sequence: u64| {
        assert!(candidates(storage, k).is_empty());
        assert_eq!(report(storage, 0).visible, 0);
        assert_eq!(report(storage, 0).sequence, sequence);
    };
    // The header's command held.
    let mut fill = reserve(&storage, &key(1), 4, 100).unwrap();
    assert_eq!(
        fill.receive(&mut dev.volume, &bytes(104, 1), &mut ample_io()),
        Ok(104)
    );
    let header = *write_tokens(&dev.control).last().unwrap();
    dev.control.hold(header);
    let mut out = Vec::with_capacity(4);
    step(&mut dev.volume, &dev.control, &mut out);
    let progress = fill.progress(&dev.volume);
    assert_eq!((progress.submitted_units, progress.completed_units), (1, 0));
    assert_eq!(progress.outstanding_units, 1, "the held header counts");
    assert!(!fill.is_ready(&dev.volume));
    let sequence = report(&storage, 0).sequence;
    assert_eq!(
        fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .err(),
        Some(FillPublishError::Incomplete)
    );
    unchanged(&storage, &key(1), sequence);
    dev.control.release(header);
    settle(&mut dev.volume, &dev.control);

    // The header's completion dropped: the command never reaches a terminal.
    let mut fill = reserve(&storage, &key(2), 4, 100).unwrap();
    assert_eq!(
        fill.receive(&mut dev.volume, &bytes(104, 2), &mut ample_io()),
        Ok(104)
    );
    let header = *write_tokens(&dev.control).last().unwrap();
    dev.control.fault(header, Fault::DropCompletion);
    for _ in 0..4 {
        step(&mut dev.volume, &dev.control, &mut out);
    }
    assert!(!fill.is_ready(&dev.volume));
    assert_eq!(
        fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .err(),
        Some(FillPublishError::Incomplete)
    );
    unchanged(&storage, &key(2), sequence);

    // A payload command that ends short, torn or failed fails the set.
    let len = 2 * BUFFER as usize + 1000;
    for (n, fault) in [
        Fault::Short { units: 1 },
        Fault::TornWrite { sectors: 1 },
        Fault::Status(DeviceStatus::Kernel(-5)),
    ]
    .into_iter()
    .enumerate()
    {
        let k = key(3 + n as u8);
        let mut fill = reserve(&storage, &k, 0, len).unwrap();
        let tokens = write_tokens(&dev.control).len();
        assert_eq!(
            fill.receive(&mut dev.volume, &bytes(len, 3), &mut ample_io()),
            Ok(len)
        );
        // The submits counted every command and its units outstanding.
        let commands = write_tokens(&dev.control).len() - tokens;
        assert!(
            commands >= 2,
            "{fault:?}: the fill submits several commands"
        );
        let progress = fill.progress(&dev.volume);
        assert_eq!(
            (
                progress.outstanding_commands as usize,
                progress.outstanding_units
            ),
            (commands, progress.len_units),
            "{fault:?}"
        );
        dev.control.fault(write_tokens(&dev.control)[tokens], fault);
        settle(&mut dev.volume, &dev.control);
        let slot = fill.id().slot_index();
        assert_eq!(
            refs(&storage, slot),
            0,
            "{fault:?}: the right ends with the set's last terminal"
        );
        let progress = fill.progress(&dev.volume);
        assert!(progress.failed, "{fault:?}");
        assert_eq!(progress.outstanding_commands, 0, "{fault:?}");
        assert_eq!(progress.outstanding_units, 0, "{fault:?}");
        assert_eq!(progress.submitted_units, progress.len_units, "{fault:?}");
        // The faulted command's four units never count as complete.
        assert_eq!(
            progress.completed_units,
            progress.len_units - 4,
            "{fault:?}"
        );
        assert!(!fill.is_ready(&dev.volume));
        assert_eq!(
            fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .err(),
            Some(FillPublishError::Incomplete),
            "{fault:?}"
        );
        unchanged(&storage, &k, sequence);
    }
}

/// The sibling of the failed payload commands: the same fill of two write
/// buffers and 1000 bytes with no fault. The submits count every command
/// and its units outstanding, and once every command is written the set is
/// not failed, no command or unit is outstanding and every unit is complete.
#[test]
fn a_fill_of_several_written_commands_ends_with_no_unit_outstanding() {
    let storage = wide(8, 8);
    let buffers = arena_with(4, 9);
    let mut dev = Device::new(&storage, &buffers);
    let len = 2 * BUFFER as usize + 1000;
    let mut fill = reserve(&storage, &key(3), 0, len).unwrap();
    let tokens = write_tokens(&dev.control).len();
    assert_eq!(
        fill.receive(&mut dev.volume, &bytes(len, 3), &mut ample_io()),
        Ok(len)
    );
    let commands = write_tokens(&dev.control).len() - tokens;
    assert!(commands >= 2, "the fill submits several commands");
    let progress = fill.progress(&dev.volume);
    assert_eq!(
        (
            progress.outstanding_commands as usize,
            progress.outstanding_units
        ),
        (commands, progress.len_units)
    );
    settle(&mut dev.volume, &dev.control);
    let progress = fill.progress(&dev.volume);
    assert!(!progress.failed);
    assert_eq!(
        (progress.outstanding_commands, progress.outstanding_units),
        (0, 0)
    );
    assert_eq!(
        (progress.submitted_units, progress.completed_units),
        (progress.len_units, progress.len_units)
    );
}

/// `s4n-padding-zeroed`: with the receive-write buffers reused from an
/// earlier fill of `0xFF` bytes and the device holding `0xEE` where the
/// record goes, every byte of the extent outside the header and the payload
/// reads zero: the device holds exactly the record the test builds, for a
/// record of one segment and one of three.
#[test]
fn every_byte_outside_the_header_and_payload_reads_zero_on_the_device() {
    let storage = wide(4, 8);
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&storage, &buffers);
    let dirty = vec![0xFF; 3 * BUFFER as usize];
    let mut stale = reserve(&storage, &key(9), 64, dirty.len() - 64).unwrap();
    dev.fill(&mut stale, &dirty);
    drop(stale);
    for (n, (metadata, body)) in [(5usize, 99usize), (64, 2 * BUFFER as usize + 777)]
        .into_iter()
        .enumerate()
    {
        let k = key(n as u8 + 1);
        let meta = bytes(metadata, 11 + n as u64);
        let body = bytes(body, 12 + n as u64);
        let mut fill = reserve(&storage, &k, meta.len(), body.len()).unwrap();
        let locator = locator_of(&storage, &fill);
        place(
            &storage,
            &dev.control,
            locator,
            &vec![0xEE; locator.len_units() as usize * IO_UNIT],
        );
        let payload: Vec<u8> = meta.iter().chain(&body).copied().collect();
        dev.fill(&mut fill, &payload);
        let expected = record_bytes(&storage, k, fill.id(), SESSION, &meta, &body);
        assert_eq!(
            extent(&storage, &dev.control, locator),
            expected,
            "metadata {metadata}"
        );
        fill.abort();
    }
}

/// `s4n-abort-holds-extent`, `s4n-right-before-first-submit`,
/// `s4n-right-released-last-terminal`, D8: the fill's right is counted from
/// its first submit to its last terminal. An owner that ends with its write
/// held, whether the drop takes the pool gate or parks behind it, leaves
/// the abandonment flag set and the count at one; service holds the slot,
/// `Filling`-parked or retired, and no reservation receives its extent,
/// until the write's terminal releases the right and service returns it.
#[test]
fn an_abandoned_fill_with_a_write_in_flight_is_held_until_its_last_terminal() {
    abandoned_fill(false);
}

/// The header write's hold ends ahead of the count's reading: the write
/// reaches its terminal there, the right is released, and the reading that
/// requires the count at one finds zero.
#[test]
#[should_panic(expected = "held to the last terminal")]
fn negative_control_a_header_released_ahead_of_the_count_reads_no_held_right() {
    abandoned_fill(true);
}

/// Payload units of the abandoned fill's volume: the fill's nine, two
/// reservations of two and the clean reserve's one. The reservations beside
/// the fill's extent therefore end for want of units, with the reserve's
/// unit alone left free: a third would charge two units beside that reserve.
/// The fixture's configuration is refused on a smaller volume.
const ABANDONED_UNITS: usize = 9 + 2 * 2 + 1;

/// A fill abandoned with its header write held, once with the abort taking
/// the pool gate and once parked behind it. With `header_released_early` the
/// header's hold ends, and the volume settles, between the payload
/// completions and the check that the count is one: the run asserts the
/// planted state there, the header's terminal applied, no command with the
/// device and the right released, and the first pass stops at that check.
/// Otherwise the hold ends after the reservations that probe the extent:
/// they are taken until the storage refuses one, none shares a unit with the
/// extent, the refusal is the one for want of units, and fewer units stay
/// free than the extent holds, so an extent returned early would have been
/// granted in part wherever the allocator places a grant. The run then reads
/// that the last service pass returns the slot beside those dropped
/// reservations.
fn abandoned_fill(header_released_early: bool) {
    for parked in [false, true] {
        let storage = wide_over(4, 8, ABANDONED_UNITS);
        let buffers = arena_with(4, 5);
        let mut dev = Device::new(&storage, &buffers);
        // Three commands; the two payload ones complete while the header's
        // is held, and the right stays counted through them.
        let len = 2 * BUFFER as usize + 100;
        let mut fill = reserve(&storage, &key(1), 4, len - 4).unwrap();
        let slot = fill.id().slot_index();
        let locator = locator_of(&storage, &fill);
        assert_eq!(refs(&storage, slot), 0);
        assert_eq!(
            fill.receive(&mut dev.volume, &bytes(len, 1), &mut ample_io()),
            Ok(len)
        );
        assert_eq!(
            refs(&storage, slot),
            1,
            "the right precedes the first submit"
        );
        let header = *write_tokens(&dev.control).last().unwrap();
        dev.control.hold(header);
        let mut out = Vec::with_capacity(4);
        turn_until(|| {
            step(&mut dev.volume, &dev.control, &mut out);
            fill.progress(&dev.volume).completed_units > 0
        });
        assert_eq!(
            fill.progress(&dev.volume).completed_units,
            locator.len_units() - 4
        );
        if header_released_early {
            let ends = dev.volume.write_ends();
            dev.control.release(header);
            settle(&mut dev.volume, &dev.control);
            assert_eq!(
                (
                    dev.volume.write_ends() - ends,
                    dev.control.outstanding(),
                    refs(&storage, slot)
                ),
                (1, 0, 0),
                "planted: the header write's terminal is applied, the device holds no command and the right is released"
            );
        }
        assert_eq!(refs(&storage, slot), 1, "held to the last terminal");
        let held = parked.then(|| storage.live_pool().unwrap().lock().unwrap());
        fill.abort();
        drop(held);
        let live = storage.live_pool().unwrap();
        assert_ne!(live.flags(slot) & ABANDONED, 0);
        let state = if parked {
            SlotState::Filling
        } else {
            SlotState::Retired
        };
        assert_eq!(storage.slot_state(SlotIndex(slot)).unwrap().0, state);
        let pass = storage.service(&mut WorkBudget::new(1 << 12)).unwrap();
        assert_eq!((pass.serviced, pass.held), (0, 1), "parked {parked}");
        assert_eq!(refs(&storage, slot), 1);
        // No reservation receives the held extent while its write is in flight.
        let (others, refusal) = reserve_until_refused(&storage);
        for other in &others {
            let other_locator = other.locator();
            let overlap = other_locator.start_unit()
                < locator.start_unit() + u64::from(locator.len_units())
                && locator.start_unit()
                    < other_locator.start_unit() + u64::from(other_locator.len_units());
            assert!(
                !overlap,
                "parked {parked}: a reservation reused the extent under a write"
            );
        }
        assert!(
            !others.is_empty(),
            "parked {parked}: premise: the storage grants reservations beside the held extent"
        );
        assert_eq!(
            refusal,
            ReserveError::CleanReserve,
            "parked {parked}: the storage refuses the next reservation for want of free units"
        );
        let free = partition(&storage).0.free / IO_UNIT;
        assert!(
            free < locator.len_units() as usize,
            "parked {parked}: fewer units stay free than the held extent holds: {free} free, {} held",
            locator.len_units()
        );
        let granted = others.len();
        drop(others);
        assert_eq!(dev.volume.write_sets(), 1, "the set outlives its fill");
        dev.control.release(header);
        settle(&mut dev.volume, &dev.control);
        assert_eq!(refs(&storage, slot), 0, "released at the last terminal");
        assert_eq!(dev.volume.write_sets(), 0, "freed at the last terminal");
        assert_ne!(
            storage.slot_state(SlotIndex(slot)).unwrap().0,
            SlotState::Free,
            "parked {parked}: the slot is not free ahead of the service pass"
        );
        let pass = storage.service(&mut WorkBudget::new(1 << 12)).unwrap();
        assert_eq!(
            (pass.serviced, pass.held),
            (granted + 1, 0),
            "parked {parked}: service returns the slot and each dropped reservation behind the last terminal"
        );
        assert_eq!(
            storage.slot_state(SlotIndex(slot)).unwrap().0,
            SlotState::Free
        );
    }
}

/// `s4n-right-released-last-terminal`: a fill abandoned with two writes in
/// flight keeps its right and its write set through the terminal of the
/// first of them. Service holds the slot there, and only the terminal of the
/// last write releases the right, frees the set and lets service return the
/// slot.
#[test]
fn an_abandoned_fill_keeps_its_right_and_set_past_a_terminal_that_is_not_its_last() {
    abandoned_with_two_in_flight(false);
}

/// The header write's hold ends with the payload write's, so both reach
/// their terminals ahead of the count's reading: the right is released
/// there, and the reading that requires the count at one finds zero.
#[test]
#[should_panic(expected = "held past a terminal that is not the last")]
fn negative_control_both_held_writes_released_ahead_of_the_count_read_no_held_right() {
    abandoned_with_two_in_flight(true);
}

/// A fill of three write commands abandoned while the device holds its
/// second payload write and its header write. The payload write's hold ends
/// behind the abandonment; with `header_released_early` the header's ends
/// with it and the volume settles, the run asserts that planted state, both
/// terminals applied, no command with the device and the right released,
/// and stops at the count's reading. Otherwise the volume applies the
/// payload write's terminal with the header write held, and the run reads
/// the count, the set and a service pass there, then ends the header's hold
/// and reads that the next service pass returns the slot.
fn abandoned_with_two_in_flight(header_released_early: bool) {
    let storage = wide(4, 8);
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&storage, &buffers);
    let len = 2 * BUFFER as usize + 100;
    let mut fill = reserve(&storage, &key(1), 4, len - 4).unwrap();
    let slot = fill.id().slot_index();
    assert_eq!(
        fill.receive(&mut dev.volume, &bytes(len, 1), &mut ample_io()),
        Ok(len)
    );
    let writes = write_tokens(&dev.control);
    let [_, payload, header] = writes[..] else {
        panic!("premise: the fill submits two payload writes and its header write: {writes:?}");
    };
    dev.control.hold(payload);
    dev.control.hold(header);
    let mut out = Vec::with_capacity(4);
    turn_until(|| {
        step(&mut dev.volume, &dev.control, &mut out);
        fill.progress(&dev.volume).completed_units > 0
    });
    assert_eq!(
        fill.progress(&dev.volume).outstanding_commands,
        2,
        "premise: the first payload write ended and two writes are in flight at the abandonment"
    );
    let ends = dev.volume.write_ends();
    fill.abort();
    dev.control.release(payload);
    if header_released_early {
        dev.control.release(header);
        settle(&mut dev.volume, &dev.control);
        assert_eq!(
            (
                dev.volume.write_ends() - ends,
                dev.control.outstanding(),
                refs(&storage, slot)
            ),
            (2, 0, 0),
            "planted: both held writes' terminals are applied, the device holds no command and the right is released"
        );
    } else {
        turn_until(|| {
            step(&mut dev.volume, &dev.control, &mut out);
            dev.volume.write_ends() > ends
        });
        assert_eq!(
            (dev.volume.write_ends() - ends, dev.control.outstanding()),
            (1, 1),
            "premise: the payload write's terminal is applied and the device holds the header write alone"
        );
    }
    assert_eq!(
        refs(&storage, slot),
        1,
        "held past a terminal that is not the last"
    );
    assert_eq!(
        dev.volume.write_sets(),
        1,
        "the set outlives a terminal that is not its last"
    );
    let pass = storage.service(&mut WorkBudget::new(1 << 12)).unwrap();
    assert_eq!(
        (pass.serviced, pass.held),
        (0, 1),
        "service holds the slot under the header write"
    );
    dev.control.release(header);
    settle(&mut dev.volume, &dev.control);
    assert_eq!(refs(&storage, slot), 0, "released at the last terminal");
    assert_eq!(dev.volume.write_sets(), 0, "freed at the last terminal");
    assert_ne!(
        storage.slot_state(SlotIndex(slot)).unwrap().0,
        SlotState::Free,
        "the slot is not free ahead of the service pass"
    );
    let pass = storage.service(&mut WorkBudget::new(1 << 12)).unwrap();
    assert_eq!(
        (pass.serviced, pass.held),
        (1, 0),
        "service returns the slot behind the last terminal"
    );
    assert_eq!(
        storage.slot_state(SlotIndex(slot)).unwrap().0,
        SlotState::Free
    );
}

/// A fill's first write submit installs the slot's right before the driver
/// call, so a submit that unwinds leaves the right counted with nothing
/// marked written. Aborting or dropping that fill abandons the extent in
/// place: the slot keeps its right and its `ABANDONED` flag, the pool gate
/// stays usable, and the proven stop fails the unwound set, releases the
/// right and frees the slot.
#[test]
fn a_fill_whose_first_submit_unwound_is_abandoned_until_the_proven_stop() {
    for drops in [false, true] {
        let mut storage = wide(2, 8);
        let buffers = arena();
        let mut dev = Device::new(&storage, &buffers);
        let mut fill = reserve(&storage, &key(1), 4, 100).unwrap();
        let slot = fill.id().slot_index();
        dev.control.unwind_next(Some(Unwind::Submit));
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            fill.receive(&mut dev.volume, &bytes(104, 1), &mut ample_io())
        }))
        .is_err();
        dev.control.unwind_next(None);
        assert!(unwound, "drops {drops}");
        assert!(dev.volume.is_lost(), "drops {drops}");
        let progress = fill.progress(&dev.volume);
        assert_eq!(
            (progress.submitted_units, progress.outstanding_commands),
            (0, 1),
            "drops {drops}: the unwound submit stays counted"
        );
        assert_eq!(refs(&storage, slot), 1, "drops {drops}");
        if drops {
            drop(fill);
        } else {
            fill.abort();
        }
        let live_pool = storage.live_pool().unwrap();
        assert!(
            live_pool.try_lock_quiet().is_ok(),
            "drops {drops}: the gate stays usable"
        );
        assert_eq!(
            refs(&storage, slot),
            1,
            "drops {drops}: the right outlives the fill"
        );
        assert_ne!(live_pool.flags(slot) & ABANDONED, 0, "drops {drops}");
        assert_eq!(
            records(&storage),
            [departed(1, false), Record::Free],
            "drops {drops}"
        );
        dev.control.set_quiesce(QuiesceMode::Reset);
        let _ = dev.volume.close();
        settle(&mut dev.volume, &dev.control);
        assert_eq!(
            refs(&storage, slot),
            0,
            "drops {drops}: released at the proven stop"
        );
        assert_eq!(dev.volume.write_sets(), 0, "drops {drops}");
        storage.service(&mut WorkBudget::new(1 << 12)).unwrap();
        assert_eq!(
            storage.slot_state(SlotIndex(slot)).unwrap().0,
            SlotState::Free,
            "drops {drops}"
        );
        drop(dev);
        assert_eq!(service(&storage).released, 1, "drops {drops}");
        let finalized = finalize(&mut storage);
        assert!(
            matches!(
                finalized,
                Ok(Finalization::Drained | Finalization::Closing(_))
            ),
            "drops {drops}: {finalized:?}"
        );
    }
}

/// A fill dropped by the unwind of its own frame, after its first write
/// submit unwound, abandons its extent in place during that unwind, so the
/// unwind reaches its catch and the process keeps running. The case runs in
/// a fresh child: a disposal that panicked while the frame unwinds would
/// abort the process.
#[test]
fn a_fill_dropped_by_its_frame_s_unwind_abandons_without_aborting() {
    exact_child::run(
        "storage::writable_tests::a_fill_dropped_by_its_frame_s_unwind_abandons_without_aborting",
        Duration::from_secs(60),
        || {
            let storage = wide(2, 8);
            let buffers = arena();
            let mut dev = Device::new(&storage, &buffers);
            let slot = std::cell::Cell::new(None);
            let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut fill = reserve(&storage, &key(1), 4, 100).unwrap();
                slot.set(Some(fill.id().slot_index()));
                dev.control.unwind_next(Some(Unwind::Submit));
                let _ = fill.receive(&mut dev.volume, &bytes(104, 1), &mut ample_io());
            }))
            .is_err();
            dev.control.unwind_next(None);
            assert!(unwound);
            let slot = slot.get().expect("the fill was reserved");
            let live_pool = storage.live_pool().unwrap();
            assert!(live_pool.try_lock_quiet().is_ok());
            assert_eq!(refs(&storage, slot), 1);
            assert_ne!(live_pool.flags(slot) & ABANDONED, 0);
            assert_eq!(records(&storage), [departed(1, false), Record::Free]);
        },
    );
}

/// `s4n-read-share-and-ops`, fill part: with reads holding every one of
/// the volume's `read_ops` table slots, a fill still submits, completes and
/// publishes.
#[test]
fn with_reads_holding_every_read_slot_a_fill_still_publishes() {
    let storage = wide(4, 8);
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&storage, &buffers);
    let mut leases = Vec::new();
    for n in [1u8, 2, 9] {
        let mut fill = reserve(&storage, &key(n), 4, 100).unwrap();
        dev.fill(&mut fill, &bytes(104, u64::from(n)));
        leases.push(
            fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap(),
        );
    }
    let third = leases.pop().unwrap();
    let reads: Vec<_> = leases
        .iter()
        .map(|lease| {
            let op = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
            let token = dev
                .control
                .events()
                .iter()
                .rev()
                .find_map(|event| match event {
                    Event::Submitted(token, Operation::Read) => Some(*token),
                    _ => None,
                })
                .unwrap();
            dev.control.hold(token);
            (op, token)
        })
        .collect();
    let refused = dev.volume.read(third, u64::MAX).unwrap_err();
    assert_eq!(
        refused.refusal,
        super::ReadRefusal::OpsExhausted,
        "the two reads hold every read slot"
    );
    assert!(
        refused.lease.is_some(),
        "a refusal before admission returns the lease"
    );
    let payload = bytes(104, 3);
    let mut fill = reserve(&storage, &key(3), 4, 100).unwrap();
    assert_eq!(
        fill.receive(&mut dev.volume, &payload, &mut ample_io()),
        Ok(104)
    );
    let mut out = Vec::with_capacity(4);
    for _ in 0..8 {
        step(&mut dev.volume, &dev.control, &mut out);
    }
    assert!(out.is_empty(), "the held reads deliver nothing");
    assert!(fill.is_ready(&dev.volume));
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    for (_, token) in reads {
        dev.control.release(token);
    }
    settle(&mut dev.volume, &dev.control);
    assert_eq!(dev.read(&lease), payload);
}

/// A write set whose fill ended with nothing outstanding is reclaimed when
/// the array is full: with one fill record the array holds `1 + depth`
/// sets, and many more fills that each begin a set and abort still each
/// get one.
#[test]
fn write_sets_of_ended_fills_are_reclaimed_when_the_array_is_full() {
    let storage = wide(1, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    for n in 0..3 * u32::from(super::volume_fixture::DEPTH) {
        let mut fill = reserve(&storage, &key(1), 0, 100).unwrap();
        assert_eq!(
            fill.receive(&mut dev.volume, &[n as u8; 10], &mut ample_io()),
            Ok(10),
            "fill {n}"
        );
        fill.abort();
        service(&storage);
    }
}

/// A fill driven through another storage's volume touches nothing there:
/// `receive` refuses `ForeignVolume`, `progress` reports nothing submitted,
/// and `publish` refuses `ForeignVolume` before any shard gate, so the foreign
/// volume's own set at the same array slot is neither read as this fill's
/// readiness nor ended, and its fill still publishes.
#[test]
fn a_fill_refuses_another_storage_s_volume() {
    let (storage, other) = (wide(2, 8), wide(2, 8));
    let (buffers, other_buffers) = (arena(), arena());
    let mut dev = Device::new(&storage, &buffers);
    let mut foreign = Device::new(&other, &other_buffers);
    let payload = bytes(3 * 8192, 1);
    let mut stranger = reserve(&other, &key(2), 0, payload.len()).unwrap();
    foreign.fill(&mut stranger, &payload);
    let mut fill = reserve(&storage, &key(1), 0, payload.len()).unwrap();
    dev.fill(&mut fill, &payload);
    assert!(fill.is_ready(&dev.volume));
    let before = foreign.volume.report();
    assert_eq!(
        fill.receive(&mut foreign.volume, &[], &mut ample_io()),
        Err(ReceiveError::ForeignVolume)
    );
    assert_eq!(fill.progress(&foreign.volume).submitted_units, 0);
    assert!(!fill.is_ready(&foreign.volume));
    assert_eq!(
        fill.publish(&mut foreign.volume, u64::MAX, TRIES, &mut budget())
            .err(),
        Some(FillPublishError::ForeignVolume)
    );
    assert_eq!(foreign.volume.report(), before);
    assert_eq!(report(&storage, 0).visible, 0, "nothing published here");
    let lease = stranger
        .publish(&mut foreign.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert_eq!(foreign.read(&lease), payload);
}

/// Attach refuses a receive-write pool below `sum(F[s]) + 1` buffers, since
/// each live fill keeps its first segment's buffer until its last payload
/// byte; at `sum(F[s]) + 1`, `sum(F[s])` fills of three segments each,
/// received in turn a unit at a time, all become ready and publish.
#[test]
fn receive_buffers_cover_every_fill_s_first_segment_and_one_more() {
    use super::volume::{AttachError, Volume};
    use super::volume_fixture::{DEPTH, TICK, device_with};
    let storage = wide(3, 8);
    let short = arena_with(4, 3);
    let (disk, _control) = device_with(7, BUFFER);
    let mut charge = super::ledger::EngineBudget::new(1 << 24);
    let refused = Volume::attach(
        &storage,
        &short,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture(),
        DEPTH,
        TICK,
        &mut charge,
    );
    assert_eq!(
        refused.err().map(|(error, _)| error),
        Some(AttachError::ReceiveBuffersBelowFills {
            buffers: 3,
            needed: 4
        })
    );
    let buffers = arena_with(4, 4);
    let mut dev = Device::new(&storage, &buffers);
    let payload = bytes(2 * BUFFER as usize + 100, 5);
    let mut fills: Vec<_> = (1..=3)
        .map(|n| reserve(&storage, &key(n), 0, payload.len()).unwrap())
        .collect();
    let mut taken = [0; 3];
    let mut out = Vec::with_capacity(16);
    for _ in 0..256 {
        for (fill, taken) in fills.iter_mut().zip(&mut taken) {
            let end = (*taken + IO_UNIT).min(payload.len());
            if let Ok(count) = fill.receive(&mut dev.volume, &payload[*taken..end], &mut ample_io())
            {
                *taken += count;
            }
        }
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
        if fills.iter().all(|fill| fill.is_ready(&dev.volume)) {
            break;
        }
    }
    for fill in fills {
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert_eq!(dev.read(&lease), payload);
    }
}

#[test]
fn a_write_set_refuses_the_tag_65_535_and_names_the_tag_65_534_at_its_write_s_end() {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let payload = bytes(1_000, 3);
    let mut fill = reserve(&storage, &key(1), 0, payload.len()).unwrap();
    let taken = fill.receive(&mut dev.volume, &payload, &mut ample_io());
    assert_eq!(taken, Ok(payload.len()));
    assert!(!fill.tag_writes(&mut dev.volume, 65_535));
    assert!(fill.tag_writes(&mut dev.volume, 65_534));
    settle(&mut dev.volume, &dev.control);
    let mut ended = Vec::new();
    dev.volume.take_ended(|tag| ended.push(tag));
    assert_eq!(ended, [65_534]);
}

#[test]
fn a_fill_of_one_unit_stages_on_a_small_buffer_and_a_fill_of_five_units_on_a_receive_write_buffer()
{
    use super::device::PoolKind::{ReceiveSmall, ReceiveWrite};
    let storage = wide(4, 8);
    let buffers = arena_classed((3, BUFFER), (2, SMALL_EXTENT));
    let mut dev = Device::new(&storage, &buffers);
    let free = |kind| buffers.report(kind).free;
    assert_eq!((free(ReceiveSmall), free(ReceiveWrite)), (2, 3));
    let short = bytes(1_000, 3);
    let mut small: Vec<_> = (1..=3)
        .map(|n| reserve(&storage, &key(n), 0, short.len()).unwrap())
        .collect();
    let taken = small
        .iter_mut()
        .map(|fill| fill.receive(&mut dev.volume, &short[..500], &mut ample_io()));
    let taken: Vec<_> = taken.collect();
    assert_eq!(
        taken,
        [Ok(500), Ok(500), Err(ReceiveError::PoolExhausted)],
        "two small buffers stage two fills of one unit, and the third finds none"
    );
    assert_eq!((free(ReceiveSmall), free(ReceiveWrite)), (0, 3));
    assert_eq!(
        dev.volume.held_buffers(),
        2,
        "two fills hold a small buffer each"
    );
    let long = bytes(BUFFER as usize + 1_000, 4);
    let mut large = reserve(&storage, &key(4), 0, long.len()).unwrap();
    let first = large.receive(&mut dev.volume, &long[..500], &mut ample_io());
    assert_eq!(first, Ok(500));
    assert_eq!(
        (free(ReceiveSmall), free(ReceiveWrite)),
        (0, 2),
        "a record of 17,504 bytes stages on a receive-write buffer"
    );
    assert_eq!(dev.volume.held_buffers(), 3);
    let mut out = Vec::with_capacity(16);
    let mut sent = [500, 500, 0, 500];
    let payloads = [&short, &short, &short, &long];
    small.push(large);
    for _ in 0..64 {
        for ((fill, sent), payload) in small.iter_mut().zip(&mut sent).zip(payloads) {
            if let Ok(count) = fill.receive(&mut dev.volume, &payload[*sent..], &mut ample_io()) {
                *sent += count;
            }
        }
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    assert_eq!((free(ReceiveSmall), free(ReceiveWrite)), (2, 3));
    assert_eq!(dev.volume.held_buffers(), 0);
    for (fill, payload) in small.into_iter().zip(payloads) {
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert_eq!(&dev.read(&lease), payload);
    }
}

#[test]
fn four_fills_of_three_segments_stand_still_over_three_receive_write_buffers_and_two_of_them_end() {
    use super::device::PoolKind::{ReceiveSmall, ReceiveWrite};
    let (large, small) = (2 * BUFFER as usize + 100, 1_000);
    for (lens, staged, ends) in [
        ([large; 4], [true, true, true, false], false),
        ([large, large, small, small], [true; 4], true),
    ] {
        let storage = wide(4, 8);
        let buffers = arena_classed((3, BUFFER), (2, SMALL_EXTENT));
        let mut dev = Device::new(&storage, &buffers);
        let payloads = lens.map(|len| bytes(len, 5));
        let mut fills: Vec<_> = (1..=4)
            .map(|n| reserve(&storage, &key(n), 0, lens[usize::from(n) - 1]).unwrap())
            .collect();
        let mut taken = [0; 4];
        let mut out = Vec::with_capacity(16);
        for _ in 0..256 {
            for ((fill, taken), payload) in fills.iter_mut().zip(&mut taken).zip(&payloads) {
                let end = (*taken + IO_UNIT).min(payload.len());
                let piece = &payload[*taken..end];
                if let Ok(count) = fill.receive(&mut dev.volume, piece, &mut ample_io()) {
                    *taken += count;
                }
            }
            step(&mut dev.volume, &dev.control, &mut out);
            out.clear();
        }
        assert_eq!(taken.map(|taken| taken > 0), staged, "{lens:?}: {taken:?}");
        let ready: Vec<_> = fills
            .iter()
            .map(|fill| fill.is_ready(&dev.volume))
            .collect();
        assert_eq!(ready, [ends; 4], "{lens:?}: {taken:?}");
        let free = [ReceiveWrite, ReceiveSmall].map(|kind| buffers.report(kind).free);
        if ends {
            assert_eq!(free, [3, 2]);
        } else {
            assert_eq!(free, [0, 2], "a later segment takes no small buffer");
            assert!(
                taken.iter().all(|&taken| taken < BUFFER as usize),
                "{taken:?}"
            );
        }
    }
}

#[test]
fn two_small_fills_side_by_side_leave_in_one_joined_command_on_a_receive_write_buffer() {
    use super::device::PoolKind::{ReceiveSmall, ReceiveWrite};
    let mut config = wide_config(8, 128);
    config.volume.write_join = 2 * BUFFER;
    let storage = wide_from(2, &config);
    let buffers = arena_classed((2, 2 * BUFFER), (2, SMALL_EXTENT));
    let (volume, control) = attach_with(&storage, &buffers, 2 * BUFFER);
    let mut dev = Device { volume, control };
    let free = |kind| buffers.report(kind).free;
    let payload = bytes(3 * IO_UNIT - 200, 6);
    let mut fills: Vec<_> = (1..=2)
        .map(|n| reserve(&storage, &key(n), 0, payload.len()).unwrap())
        .collect();
    let before = dev.control.accepted(Operation::Write);
    for fill in &mut fills {
        let taken = fill.receive(&mut dev.volume, &payload, &mut ample_io());
        assert_eq!(taken, Ok(payload.len()));
    }
    assert_eq!(
        (free(ReceiveSmall), free(ReceiveWrite)),
        (2, 1),
        "the run of six units holds one receive-write buffer of 32,768 bytes"
    );
    assert_eq!(dev.volume.waiting_runs(), 1);
    dev.volume.flush_writes();
    assert_eq!(dev.control.accepted(Operation::Write) - before, 1);
    settle(&mut dev.volume, &dev.control);
    assert_eq!((free(ReceiveSmall), free(ReceiveWrite)), (2, 2));
    for fill in fills {
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert_eq!(dev.read(&lease), payload);
    }
}

/// A run of one small record holds the record's own buffer up to its command's end. It takes a receive-write buffer
/// at the first segment behind it that needs the room, and where none stands free the segment opens a run of its own.
#[test]
fn a_small_fill_that_no_other_joins_leaves_from_the_buffer_it_came_in() {
    use super::device::PoolKind::{ReceiveSmall, ReceiveWrite};
    let mut config = wide_config(8, 128);
    config.volume.write_join = 2 * BUFFER;
    let payload = bytes(3 * IO_UNIT - 200, 6);
    for (fills, taken, held, commands) in [(1, 0, (1, 2), 1), (2, 0, (2, 1), 1), (2, 2, (0, 0), 2)]
    {
        let named = format!("{fills} fills beside {taken} taken receive-write buffers");
        let storage = wide_from(2, &config);
        let buffers = arena_classed((2, 2 * BUFFER), (2, SMALL_EXTENT));
        let (volume, control) = attach_with(&storage, &buffers, 2 * BUFFER);
        let mut dev = Device { volume, control };
        let free = || [ReceiveSmall, ReceiveWrite].map(|kind| buffers.report(kind).free);
        let others: Vec<_> = (0..taken)
            .map(|_| dev.volume.acquire_write_buffer().unwrap())
            .collect();
        let mut fills: Vec<_> = (1..=fills)
            .map(|n| reserve(&storage, &key(n), 0, payload.len()).unwrap())
            .collect();
        let before = dev.control.accepted(Operation::Write);
        for fill in &mut fills {
            let taken = fill.receive(&mut dev.volume, &payload, &mut ample_io());
            assert_eq!(taken, Ok(payload.len()), "{named}");
        }
        assert_eq!(free(), <[u32; 2]>::from(held), "{named}");
        dev.volume.flush_writes();
        let sent = dev.control.accepted(Operation::Write) - before;
        assert_eq!((sent, free()), (commands, held.into()), "{named}");
        settle(&mut dev.volume, &dev.control);
        drop(others);
        assert_eq!(free(), [2, 2], "{named}");
        for fill in fills {
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap();
            assert_eq!(dev.read(&lease), payload, "{named}");
        }
    }
}

/// A record of four units fills the small buffer that its run keeps. A one-page record behind it is laid in the run and
/// needs a fifth unit there, so the run moves to a receive-write buffer ahead of the page; with none free the page goes
/// from a buffer of its own.
#[test]
fn a_page_laid_behind_a_full_small_buffer_moves_the_run_to_a_receive_write_buffer() {
    use super::device::PoolKind::{ReceiveSmall, ReceiveWrite};
    let mut config = wide_config(8, 128);
    config.volume.write_join = 2 * BUFFER;
    let payloads = [bytes(4 * IO_UNIT - 200, 6), bytes(1_000, 4)];
    for (taken, held, commands) in [(0, [2, 1], 1), (2, [0, 0], 2)] {
        let named = format!("{taken} taken receive-write buffers");
        let storage = wide_from(2, &config);
        let buffers = arena_classed((2, 2 * BUFFER), (2, SMALL_EXTENT));
        let (volume, control) = attach_with(&storage, &buffers, 2 * BUFFER);
        let mut dev = Device { volume, control };
        let free = || [ReceiveSmall, ReceiveWrite].map(|kind| buffers.report(kind).free);
        let others: Vec<_> = (0..taken)
            .map(|_| dev.volume.acquire_write_buffer().unwrap())
            .collect();
        let before = dev.control.accepted(Operation::Write);
        let mut fills = Vec::new();
        for (n, payload) in (1..).zip(&payloads) {
            let mut fill = reserve(&storage, &key(n), 0, payload.len()).unwrap();
            let received = fill.receive(&mut dev.volume, payload, &mut ample_io());
            assert_eq!(received, Ok(payload.len()), "{named}: fill {n}");
            fills.push(fill);
        }
        assert_eq!(free(), held, "{named}");
        dev.volume.flush_writes();
        let sent = dev.control.accepted(Operation::Write) - before;
        assert_eq!(sent, commands, "{named}");
        settle(&mut dev.volume, &dev.control);
        drop(others);
        assert_eq!(free(), [2, 2], "{named}");
        for (fill, payload) in fills.into_iter().zip(&payloads) {
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap();
            assert_eq!(dev.read(&lease), *payload, "{named}");
        }
    }
}

/// Small fills hold one receive-write buffer between the two of them that join, and none for one that stands alone.
/// A large body behind them, which stages its two segments in one each, therefore takes the last two in their turn, ahead
/// of any flush. Its second segment joins the run of its first, and one buffer stands free again.
#[test]
fn a_large_body_takes_the_last_free_buffers_in_the_turn_of_the_small_fills_ahead_of_it() {
    use super::device::PoolKind::ReceiveWrite;
    let mut config = wide_config(8, 128);
    config.volume.write_join = 2 * BUFFER;
    let (short, long) = (
        bytes(3 * IO_UNIT - 200, 6),
        bytes(BUFFER as usize + 1_000, 4),
    );
    for (smalls, taken) in [(1, 1), (2, 0)] {
        let named = format!("{smalls} small fills beside {taken} taken buffers");
        let storage = wide_from(3, &config);
        let buffers = arena_classed((3, 2 * BUFFER), (2, SMALL_EXTENT));
        let (volume, control) = attach_with(&storage, &buffers, 2 * BUFFER);
        let mut dev = Device { volume, control };
        let others: Vec<_> = (0..taken)
            .map(|_| dev.volume.acquire_write_buffer().unwrap())
            .collect();
        let payloads: Vec<_> = (0..smalls).map(|_| &short).chain([&long]).collect();
        let mut fills = Vec::new();
        for (n, payload) in (1..).zip(&payloads) {
            let mut fill = reserve(&storage, &key(n), 0, payload.len()).unwrap();
            let taken = fill.receive(&mut dev.volume, payload, &mut ample_io());
            assert_eq!(taken, Ok(payload.len()), "{named}: fill {n}");
            fills.push(fill);
        }
        assert_eq!(buffers.report(ReceiveWrite).free, 1, "{named}");
        dev.volume.flush_writes();
        settle(&mut dev.volume, &dev.control);
        drop(others);
        assert_eq!(buffers.report(ReceiveWrite).free, 3, "{named}");
        for (fill, payload) in fills.into_iter().zip(payloads) {
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap();
            assert_eq!(&dev.read(&lease), payload, "{named}");
        }
    }
}

/// A refused submit on the call that takes the last payload byte: the call
/// still takes every byte and returns them, the refused segment stays
/// staged with the header's segment behind it, and `progress` shows nothing
/// submitted; `receive(&[])` retries the staged segments, the header's last,
/// until `submitted_units` covers the record. Both for a final later
/// segment and for a record whose header segment is its only one.
#[test]
fn a_refused_final_submit_is_retried_by_an_empty_receive() {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    for (n, len) in [(1u8, BUFFER as usize + 1000), (2, 1000)] {
        let payload = bytes(len, u64::from(n));
        let mut fill = reserve(&storage, &key(n), 0, len).unwrap();
        let locator = locator_of(&storage, &fill);
        place(
            &storage,
            &dev.control,
            locator,
            &vec![0xEE; locator.len_units() as usize * IO_UNIT],
        );
        let tokens = write_tokens(&dev.control).len();
        dev.control.refuse_next(queue_full());
        dev.control.refuse_next(queue_full());
        assert_eq!(
            fill.receive(&mut dev.volume, &payload, &mut ample_io()),
            Ok(len)
        );
        assert_eq!(fill.received(), len as u64);
        assert_eq!(fill.progress(&dev.volume).submitted_units, 0);
        assert_eq!(write_tokens(&dev.control).len(), tokens);
        let mut retries = 0;
        while let Err(refusal) = fill.receive(&mut dev.volume, &[], &mut ample_io()) {
            assert_eq!(refusal, ReceiveError::TableFull);
            assert_eq!(fill.progress(&dev.volume).submitted_units, 0);
            retries += 1;
            assert!(retries <= 2, "two refusals were queued");
        }
        let progress = fill.progress(&dev.volume);
        assert_eq!(progress.submitted_units, progress.len_units);
        let spans = landed(
            &storage,
            &dev.control,
            locator,
            &write_tokens(&dev.control)[tokens..],
        );
        assert_eq!(spans.len(), 1 + usize::from(n == 1));
        assert_eq!(
            spans.last().unwrap().0,
            0,
            "the header's command comes last"
        );
        settle(&mut dev.volume, &dev.control);
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert_eq!(dev.read(&lease), payload);
    }
}

/// A reservation counts as written only once a submit was accepted: a fill
/// whose one submit was refused and that then aborts cancels its extent at
/// once, as an unwritten one, with no abandonment left for service.
#[test]
fn a_fill_whose_every_submit_was_refused_cancels_as_unwritten() {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let mut fill = reserve(&storage, &key(1), 0, 1000).unwrap();
    let slot = fill.id().slot_index();
    dev.control.refuse_next(queue_full());
    assert_eq!(
        fill.receive(&mut dev.volume, &bytes(1000, 1), &mut ample_io()),
        Ok(1000)
    );
    assert_eq!(fill.progress(&dev.volume).submitted_units, 0);
    fill.abort();
    assert_eq!(
        storage.slot_state(SlotIndex(slot)).unwrap().0,
        SlotState::Free
    );
    assert_eq!(partition(&storage).1.filling, 0);
}

#[test]
fn every_segment_submit_debits_one_command_and_its_bytes() {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let len = BUFFER as usize + 1000;
    let payload = bytes(len, 7);
    for (n, dimension) in [
        (1u8, BudgetDimension::Operations),
        (2, BudgetDimension::Bytes),
    ] {
        let mut short = match dimension {
            BudgetDimension::Operations => WorkBudget::with_io(0, 0, usize::MAX),
            _ => WorkBudget::with_io(0, usize::MAX, 0),
        };
        let mut fill = reserve(&storage, &key(n), 0, len).unwrap();
        let tokens = write_tokens(&dev.control).len();
        assert_eq!(fill.receive(&mut dev.volume, &payload, &mut short), Ok(len));
        assert_eq!(fill.progress(&dev.volume).submitted_units, 0);
        assert_eq!(write_tokens(&dev.control).len(), tokens);
        assert_eq!((short.operations_used(), short.bytes_used()), (0, 0));
        assert_eq!(
            fill.receive(&mut dev.volume, &[], &mut short),
            Err(ReceiveError::Budget(BudgetShort { dimension }))
        );
        let mut one = WorkBudget::with_io(0, 1, usize::MAX);
        assert_eq!(
            fill.receive(&mut dev.volume, &[], &mut one),
            Err(ReceiveError::Budget(BudgetShort {
                dimension: BudgetDimension::Operations
            })),
            "both segments wait for a second command"
        );
        assert_eq!(fill.progress(&dev.volume).submitted_units, 0);
        assert_eq!((one.operations_used(), one.bytes_used()), (0, 0));
        let mut two = WorkBudget::with_io(0, 2, usize::MAX);
        assert_eq!(fill.receive(&mut dev.volume, &[], &mut two), Ok(0));
        let progress = fill.progress(&dev.volume);
        assert_eq!(progress.submitted_units, progress.len_units);
        assert_eq!(
            (two.operations_used(), two.bytes_used()),
            (2, progress.len_units as usize * IO_UNIT)
        );
        let spans = landed(
            &storage,
            &dev.control,
            locator_of(&storage, &fill),
            &write_tokens(&dev.control)[tokens..],
        );
        assert_eq!(
            spans.last().unwrap().0,
            0,
            "the header's command comes last"
        );
        settle(&mut dev.volume, &dev.control);
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert_eq!(dev.read(&lease), payload);
    }
}

#[test]
fn an_empty_object_primes_its_header_under_the_command_budget() {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let mut fill = reserve(&storage, &key(1), 0, 0).unwrap();
    let mut none = WorkBudget::with_io(0, 0, 0);
    assert_eq!(
        fill.receive(&mut dev.volume, &[], &mut none),
        Err(ReceiveError::Budget(BudgetShort {
            dimension: BudgetDimension::Operations
        }))
    );
    assert_eq!(fill.progress(&dev.volume).submitted_units, 0);
    assert_eq!(dev.volume.report().writes_submitted, 0);
    let mut one = WorkBudget::with_io(0, 1, usize::MAX);
    assert_eq!(fill.receive(&mut dev.volume, &[], &mut one), Ok(0));
    let progress = fill.progress(&dev.volume);
    assert_eq!(progress.submitted_units, progress.len_units);
    assert_eq!(progress.outstanding_units, progress.len_units);
    assert_eq!(one.operations_used(), 1);
    assert_eq!(one.bytes_used(), progress.len_units as usize * IO_UNIT);
    assert!(
        !fill.is_ready(&dev.volume),
        "readiness waits for the terminal"
    );
    settle(&mut dev.volume, &dev.control);
    let progress = fill.progress(&dev.volume);
    assert_eq!(progress.outstanding_units, 0);
    assert!(fill.is_ready(&dev.volume));
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert!(dev.read(&lease).is_empty());
}

crate::sim::round::generated_corpus!(generated_orders_keep_every_listed_outcome:
    a_fill_refuses_another_storage_s_volume,
    a_refused_final_submit_is_retried_by_an_empty_receive,
    a_refused_submit_stays_staged_and_copies_nothing_further,
    abort_and_drop_dispose_of_the_block_before_the_record_departs,
    an_abandoned_fill_keeps_its_right_and_set_past_a_terminal_that_is_not_its_last,
    an_abandoned_fill_with_a_write_in_flight_is_held_until_its_last_terminal,
    an_empty_object_primes_its_header_under_the_command_budget,
    commands_tile_the_record_within_a_max_transfer_below_the_buffer_length,
    every_byte_outside_the_header_and_payload_reads_zero_on_the_device,
    every_segment_submit_debits_one_command_and_its_bytes,
    one_buffer_is_one_write_and_a_longer_record_submits_its_header_last,
    received_records_read_back_equal_at_unit_window_and_buffer_boundaries,
    the_header_submits_after_the_last_payload_byte_under_fragmented_receives,
    with_reads_holding_every_read_slot_a_fill_still_publishes,
);

/// A reserved bit planted on a promised placement's slot makes
/// `PlacingFill::end`'s cancel panic under the pool gate: the record stays
/// occupied, as it does for a fill's panicking disposal, the gate stays
/// poisoned, and service releases no record.
#[test]
fn a_panicking_cancel_keeps_the_ended_placements_record_occupied() {
    let fills = [1];
    let index = crate::index::IndexConfig {
        fills: &fills,
        ..super::publish_tests::index_config(&[8], (1, 1), 1)
    };
    let body = super::geometry::EXTENT_PAYLOAD as usize + 1000;
    let mut volume = crate::storage::test_volume(256 * crate::storage::IO_UNIT, 8);
    volume.block_roots = 1;
    let mut storage = super::publish_tests::storage_from(
        &super::StorageConfig {
            body_cap: body,
            volume,
            ..super::publish_tests::storage_config(8)
        },
        &index,
        TestPlatform::heap(super::publish_tests::PAGE),
    );
    let admitted = admit(&storage, 4, body);
    let placing = begin(&storage, &key(1))
        .unwrap()
        .promise_storage(admitted, Some(4), Some(body), &mut budget())
        .unwrap();
    assert_eq!(placing.placed(), 0);
    let live_pool = storage.live_pool().unwrap();
    let slots: Vec<usize> = (0..8)
        .filter(|&slot| live_pool.gate_state(slot).0 == SlotState::Filling)
        .collect();
    assert_eq!(slots.len(), 1, "the promise holds one slot");
    live_pool.edit_word(slots[0], |word| word | RESERVED_BIT);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| placing.end()));
    assert!(outcome.is_err());
    drop(outcome);
    assert!(live_pool.try_lock_quiet().is_err());
    assert_eq!(records(&storage), [live(1)]);
    assert_eq!(service(&storage).released, 0);
    assert_eq!(records(&storage), [live(1)]);
    assert_eq!(finalize(&mut storage), Err(FinalizeError::Poisoned));
}

/// A reserved bit planted on a promised placement's slot makes the park of
/// the placement's end leave the word unchanged, as a park of a malformed
/// word does, so the slot is never disposed of: the record must stay
/// occupied and undeparted while that slot is still charged, whether the
/// placement is dropped with no extent placed, dropped with every extent
/// placed, or ended while the pool gate is busy.
#[test]
fn a_dropped_placement_over_a_malformed_slot_keeps_its_record() {
    for end in ["drop", "place then drop", "end under a busy gate"] {
        let fills = [1];
        let index = crate::index::IndexConfig {
            fills: &fills,
            ..super::publish_tests::index_config(&[8], (1, 1), 1)
        };
        let body = super::geometry::EXTENT_PAYLOAD as usize + 1000;
        let mut volume = crate::storage::test_volume(256 * crate::storage::IO_UNIT, 8);
        volume.block_roots = 1;
        let storage = super::publish_tests::storage_from(
            &super::StorageConfig {
                body_cap: body,
                volume,
                ..super::publish_tests::storage_config(8)
            },
            &index,
            TestPlatform::heap(super::publish_tests::PAGE),
        );
        let admitted = admit(&storage, 4, body);
        let mut placing = begin(&storage, &key(1))
            .unwrap()
            .promise_storage(admitted, Some(4), Some(body), &mut budget())
            .unwrap();
        let live_pool = storage.live_pool().unwrap();
        let slots: Vec<usize> = (0..8)
            .filter(|&slot| live_pool.gate_state(slot).0 == SlotState::Filling)
            .collect();
        assert_eq!(slots.len(), 1, "{end}: the promise holds one slot");
        live_pool.edit_word(slots[0], |word| word | RESERVED_BIT);
        match end {
            "drop" => drop(placing),
            "place then drop" => {
                assert!(matches!(placing.place(&mut budget()), Ok(true)), "{end}");
                drop(placing);
            }
            _ => {
                let held = live_pool.lock().unwrap();
                placing.end();
                drop(held);
            }
        }
        assert_ne!(
            live_pool.word(slots[0]) & RESERVED_BIT,
            0,
            "{end}: premise: the park leaves a malformed word malformed"
        );
        service(&storage);
        assert!(
            matches!(
                records(&storage)[..],
                [Record::Occupied {
                    departed: false,
                    ..
                }]
            ),
            "{end}: the record must stay occupied while its slot is still charged: {:?}",
            records(&storage)
        );
    }
}

/// Retires one receive-write buffer of `arena`, which holds `count`: every
/// buffer starts at its last incarnation, one is taken and dropped, and the
/// others return to incarnation one. Premise: the pool then reports one
/// retired buffer and `count - 1` free.
fn retire_one_receive_buffer(arena: &super::device::BufferArena<TestPlatform>, count: usize) {
    use super::device::PoolKind;
    for index in 0..count {
        arena
            .pools()
            .set_incarnation(PoolKind::ReceiveWrite, index, u64::MAX);
    }
    drop(arena.acquire(PoolKind::ReceiveWrite).unwrap());
    for index in 0..count {
        arena
            .pools()
            .set_incarnation(PoolKind::ReceiveWrite, index, 1);
    }
    let pool = arena.report(PoolKind::ReceiveWrite);
    assert_eq!(
        (pool.retired, pool.free),
        (1, count as u32 - 1),
        "premise: one receive-write buffer retired"
    );
}

/// Attach counts only receive-write buffers that have not retired against
/// `sum(F[s]) + 1`: a retired buffer never returns to the free stack, so with
/// three fill records a pool of four buffers, one retired, leaves no buffer
/// for a later segment and attach refuses it. A pool of five, one retired,
/// attaches.
#[test]
fn a_retired_receive_buffer_counts_against_the_fill_bound_at_attach() {
    use super::volume::{AttachError, Volume};
    use super::volume_fixture::{DEPTH, TICK, device_with};
    let storage = wide(3, 8);
    for (count, refusal) in [
        (
            4,
            Some(AttachError::ReceiveBuffersBelowFills {
                buffers: 3,
                needed: 4,
            }),
        ),
        (5, None),
    ] {
        let buffers = arena_with(4, count);
        retire_one_receive_buffer(&buffers, count as usize);
        let (disk, _control) = device_with(7, BUFFER);
        let mut charge = super::ledger::EngineBudget::new(1 << 24);
        let attached = Volume::attach(
            &storage,
            &buffers,
            disk,
            crate::storage::portable::scripted::ScriptedClock::trusted(),
            crate::storage::ServingAuthority::fixture(),
            DEPTH,
            TICK,
            &mut charge,
        );
        assert_eq!(
            attached.err().map(|(error, _)| error),
            refusal,
            "{count} buffers, one retired"
        );
    }
}

#[test]
fn a_small_pool_whose_buffers_are_below_the_small_extent_counts_for_no_fill_at_attach() {
    use super::device::{PoolKind, PoolSpec, SMALL_EXTENT};
    use super::volume::{AttachError, Volume};
    use super::volume_fixture::{DEPTH, TICK, arena_of, device_with, maintenance_len, specs_with};
    let storage = wide(3, 8);
    let short = AttachError::ReceiveBuffersBelowFills {
        buffers: 3,
        needed: 4,
    };
    for (buffer_len, refusal) in [(SMALL_EXTENT / 2, Some(short)), (SMALL_EXTENT, None)] {
        let mut pools = specs_with((4, BUFFER), (3, BUFFER), maintenance_len(), 0);
        pools.push(PoolSpec {
            kind: PoolKind::ReceiveSmall,
            count: 1,
            buffer_len,
        });
        let buffers = arena_of(TestPlatform::heap(4096), &pools);
        let (disk, _control) = device_with(7, BUFFER);
        let mut charge = super::ledger::EngineBudget::new(1 << 24);
        let attached = Volume::attach(
            &storage,
            &buffers,
            disk,
            crate::storage::portable::scripted::ScriptedClock::trusted(),
            crate::storage::ServingAuthority::fixture(),
            DEPTH,
            TICK,
            &mut charge,
        );
        assert_eq!(
            attached.err().map(|(error, _)| error),
            refusal,
            "one small buffer of {buffer_len} bytes beside three receive-write buffers"
        );
    }
}

/// The hook runs once after the next reservation claims `head` and before its record's revalidation: it ors
/// `bits` into `head`'s word and takes the pool gate, which [`release_gate_held_before_revalidation`] releases.
fn hold_gate_before_revalidation(live_pool: &Pool, head: usize, bits: u64) {
    // SAFETY: the pool lives in the storage, which outlives the hook's one run inside the reservation the
    // caller makes next and the hold the caller releases before the storage ends.
    let pool: &'static Pool = unsafe { &*std::ptr::from_ref(live_pool) };
    GATE_PLANT.with(|plant| plant.set(Some((pool, head, bits))));
    INTERPOSE_BEFORE_REVALIDATION.with(|hook| {
        hook.set(Some(|_| {
            let (pool, head, bits) = GATE_PLANT.with(Cell::take).unwrap();
            pool.edit_word(head, |word| word | bits);
            GATE_HELD.with(|held| held.replace(pool.lock()));
        }));
    });
}

/// Releases the pool gate the hook of [`hold_gate_before_revalidation`] took, and returns whether it held one.
fn release_gate_held_before_revalidation() -> bool {
    GATE_HELD.with(|held| held.take()).is_some()
}

thread_local! {
    static GATE_PLANT: Cell<Option<(&'static Pool, usize, u64)>> = const { Cell::new(None) };
    static GATE_HELD: std::cell::RefCell<Option<super::tables::PoolAccess<'static>>> =
        const { std::cell::RefCell::new(None) };
}

/// Clears every hook and plant the busy-gate fixtures arm and releases any pool gate a hook holds, when
/// dropped. A test declares it right after its storage, so it drops first on a return and on an unwind,
/// and no hold or pool reference a hook keeps outlives that storage.
struct HookCleanup;

impl Drop for HookCleanup {
    fn drop(&mut self) {
        INTERPOSE_BEFORE_REVALIDATION.with(|hook| hook.set(None));
        drop(super::publication::AFTER_BIND.with(|hook| hook.borrow_mut().take()));
        GATE_PLANT.with(Cell::take);
        MOVE_PLANT.with(Cell::take);
        drop(GATE_HELD.with(|held| held.take()));
        drop(MOVE_HELD.with(|held| held.take()));
    }
}

/// A one-extent fill's end with the pool gate busy abandons its slot through a park, and a park leaves a
/// word with a reserved bit unchanged, so the slot is never disposed of: the record must stay occupied and
/// undeparted while that slot is still charged, whether the fill is aborted, dropped, refused by its
/// revalidation, refused by its publication's completion, or refused after it with the block completed.
#[test]
fn a_fill_ended_under_a_busy_gate_over_a_malformed_slot_keeps_its_record() {
    let mut freed = Vec::new();
    for end in [
        "abort",
        "drop",
        "refused revalidation",
        "refused publication",
        "refused installation",
    ] {
        let storage = ready(2);
        let _cleanup = HookCleanup;
        let live_pool = storage.live_pool().unwrap();
        let k = key(1);
        let slot = if end == "refused installation" {
            let buffers = arena();
            let mut dev = Device::new(&storage, &buffers);
            let mut fill = reserve(&storage, &k, 4, 20).unwrap();
            let slot = fill.id().slot_index();
            dev.fill(&mut fill, &[1; SMALL]);
            assert!(fill.is_ready(&dev.volume), "{end}");
            // SAFETY: the pool and the closed flag live in the storage, which outlives the hook's one run
            // inside the publication below and the hold released before the storage ends.
            let (pool, closed): (&'static Pool, &'static std::sync::atomic::AtomicBool) = unsafe {
                (
                    &*std::ptr::from_ref(live_pool),
                    &*std::ptr::from_ref(storage.closed()),
                )
            };
            super::publication::AFTER_BIND.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    pool.edit_word(slot, |word| word | RESERVED_BIT);
                    closed.store(true, Ordering::SeqCst);
                    GATE_HELD.with(|held| held.replace(pool.lock()));
                }));
            });
            let refused = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .err();
            let held = release_gate_held_before_revalidation();
            assert_eq!(refused, Some(FillPublishError::Closed), "{end}");
            assert!(held, "{end}");
            slot
        } else if end == "refused publication" {
            let buffers = arena();
            let mut dev = Device::new(&storage, &buffers);
            let mut fill = reserve(&storage, &k, 4, 20).unwrap();
            let slot = fill.id().slot_index();
            dev.fill(&mut fill, &[1; SMALL]);
            assert!(fill.is_ready(&dev.volume), "{end}");
            live_pool.edit_word(slot, |word| word | RESERVED_BIT);
            let held = live_pool.lock().unwrap();
            let refused = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .err();
            assert_eq!(refused, Some(FillPublishError::Contended), "{end}");
            drop(held);
            slot
        } else if end == "refused revalidation" {
            let attempt = begin(&storage, &k).unwrap();
            assert_eq!(invalidate(&storage, &k).unwrap().revoked, Some(1));
            let admitted = admit(&storage, 4, 20);
            let head = next_slot(&storage, &k);
            hold_gate_before_revalidation(live_pool, head, RESERVED_BIT);
            let refused = attempt
                .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget())
                .err();
            let held = release_gate_held_before_revalidation();
            assert_eq!(refused, Some(FillReserveError::Superseded), "{end}");
            assert!(held, "{end}");
            head
        } else {
            let fill = reserve(&storage, &k, 4, 20).unwrap();
            let slot = fill.id().slot_index();
            live_pool.edit_word(slot, |word| word | RESERVED_BIT);
            let held = live_pool.lock().unwrap();
            if end == "drop" {
                drop(fill);
            } else {
                fill.abort();
            }
            drop(held);
            slot
        };
        let word = live_pool.word(slot);
        let state = if end == "refused installation" {
            SlotState::Resident
        } else {
            SlotState::Filling
        };
        assert_eq!(
            word & (RESERVED_BIT | ABANDONED | super::word::STATE),
            RESERVED_BIT | state.bits(),
            "{end}: premise: the park leaves a malformed word unchanged, in its state and unflagged: {word:#x}"
        );
        service(&storage);
        if !matches!(
            records(&storage)[..],
            [
                Record::Occupied {
                    departed: false,
                    ..
                },
                Record::Free
            ]
        ) {
            freed.push((end, records(&storage)));
        }
    }
    assert!(
        freed.is_empty(),
        "the record must stay occupied while its slot is still charged: {freed:?}"
    );
}

/// Revalidation holds the shard gate across the first credit exchange after the extent claim. A panic at that
/// exchange poisons the gate even when a destructor acquired it during an earlier unwind.
#[test]
fn a_revalidation_panic_poisons_the_shard_gate_even_during_unwinding() {
    struct RunsOnDrop<F: FnMut()>(F);
    impl<F: FnMut()> Drop for RunsOnDrop<F> {
        fn drop(&mut self) {
            (self.0)();
        }
    }
    for unwinding in [false, true] {
        let storage = ready(2);
        let admitted = admit(&storage, 4, 20);
        let mut attempt = Some(begin(&storage, &key(1)).unwrap());
        INTERPOSE_BEFORE_REVALIDATION.with(|hook| {
            hook.set(Some(|_| {
                super::lease::INTERPOSE_BEFORE_CAS.with(|hook| {
                    hook.set(Some(|_| {
                        panic!("a panic before the place claim's first credit exchange")
                    }));
                });
            }));
        });
        let panicked = Cell::new(false);
        let mut reserve = || {
            let attempt = attempt.take().unwrap();
            let reserved = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                drop(attempt.reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget()));
            }));
            panicked.set(reserved.is_err());
        };
        if unwinding {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _reserver = RunsOnDrop(&mut reserve);
                panic!("an unrelated panic with a live reserver");
            }));
            assert!(outcome.is_err());
        } else {
            reserve();
        }
        assert!(
            panicked.get(),
            "premise: the revalidation panicked, unwinding={unwinding}"
        );
        assert!(
            gate(&storage).is_poisoned(),
            "the revalidation's panic poisons the shard gate, unwinding={unwinding}"
        );
    }
}

/// The slot word of a one-extent fill names another incarnation when the fill
/// ends, with the pool gate free or busy. Neither the gated retirement nor the park changes a word that names
/// another incarnation, so the slot is never disposed of, and the record must stay occupied and undeparted while
/// that slot is still charged (obligation writable-disposal-closes-before-departure: a departed record was
/// disposed of). The arm with the word intact ends the same ways, and service frees its record.
#[test]
fn a_fill_ended_over_a_slot_word_naming_another_incarnation_keeps_its_record() {
    let mut freed = Vec::new();
    for moved in [false, true] {
        for (end, busy) in [
            ("abort", false),
            ("drop", false),
            ("abort", true),
            ("drop", true),
        ] {
            let storage = ready(2);
            let live_pool = storage.live_pool().unwrap();
            let fill = reserve(&storage, &key(1), 4, 20).unwrap();
            let slot = fill.id().slot_index();
            let reserved = live_pool.word(slot);
            if moved {
                live_pool.edit_word(slot, |word| word.wrapping_add(1));
            }
            let planted = live_pool.word(slot);
            let held = busy.then(|| live_pool.lock().unwrap());
            if end == "drop" {
                drop(fill);
            } else {
                fill.abort();
            }
            drop(held);
            let context = format!("{end}, gate busy {busy}, word moved {moved}");
            if !moved {
                service(&storage);
                assert_eq!(
                    records(&storage),
                    [Record::Free, Record::Free],
                    "{context}: sibling: an intact slot is disposed of and its record freed"
                );
                continue;
            }
            assert_eq!(
                (planted as u32, planted >> 32),
                ((reserved as u32).wrapping_add(1), reserved >> 32),
                "{context}: premise: only the incarnation was moved"
            );
            assert_eq!(
                live_pool.word(slot),
                planted,
                "{context}: premise: the end leaves a word that names another incarnation unchanged"
            );
            service(&storage);
            if !matches!(
                records(&storage)[..],
                [
                    Record::Occupied {
                        departed: false,
                        ..
                    },
                    Record::Free
                ]
            ) {
                freed.push((context, records(&storage)));
            }
        }
    }
    assert!(
        freed.is_empty(),
        "the record must stay occupied while its slot is still charged: {freed:#?}"
    );
}

thread_local! {
    /// The pool, the slot and whether to take the pool gate, for the hook of [`move_incarnation_before_revalidation`].
    static MOVE_PLANT: Cell<Option<(&'static Pool, usize, bool, bool)>> = const { Cell::new(None) };
    /// The pool gate a hook took, released by [`release_moved_gate`].
    static MOVE_HELD: std::cell::RefCell<Option<super::tables::PoolAccess<'static>>> =
        const { std::cell::RefCell::new(None) };
    /// The slot word as a hook left it.
    static MOVE_WORD: Cell<u64> = const { Cell::new(0) };
}

/// Adds one to the incarnation half of `slot`'s word when `moved`, records the word, and takes the pool gate when `busy`.
fn move_incarnation(pool: &'static Pool, slot: usize, moved: bool, busy: bool) {
    if moved {
        pool.edit_word(slot, |word| word.wrapping_add(1));
    }
    MOVE_WORD.with(|word| word.set(pool.word(slot)));
    if busy {
        MOVE_HELD.with(|held| held.replace(pool.lock()));
    }
}

/// The hook runs once after the next reservation claims `head` and before its record's revalidation, as [`move_incarnation`].
fn move_incarnation_before_revalidation(live_pool: &Pool, head: usize, moved: bool, busy: bool) {
    // SAFETY: the pool lives in the storage, which outlives the hook's one run inside the reservation the caller makes next and the hold the caller releases before the storage ends.
    let pool: &'static Pool = unsafe { &*std::ptr::from_ref(live_pool) };
    MOVE_PLANT.with(|plant| plant.set(Some((pool, head, moved, busy))));
    INTERPOSE_BEFORE_REVALIDATION.with(|hook| {
        hook.set(Some(|_| {
            let (pool, head, moved, busy) = MOVE_PLANT.with(Cell::take).unwrap();
            move_incarnation(pool, head, moved, busy);
        }));
    });
}

/// Releases the pool gate a hook took, and returns whether it held one.
fn release_moved_gate() -> bool {
    MOVE_HELD.with(|held| held.take()).is_some()
}

/// The slot word of a one-extent fill names another incarnation when the fill is refused: by its revalidation, by its publication's completion, or after the completion with the block bound. Neither the gated retirement nor the park changes a word that names another incarnation, so the slot is never disposed of, and the record must stay occupied and undeparted while that slot is still charged. The siblings with the word intact are refused the same ways: each passes the conservation judge with its slot returned, retired or parked at the refusal and again after one service pass, and service frees their records.
#[test]
fn a_refused_fill_over_a_slot_word_naming_another_incarnation_keeps_its_record() {
    /// Where the fill is refused.
    #[derive(Debug, Clone, Copy)]
    enum Exit {
        /// By its revalidation, which a revocation refuses `Superseded`.
        Revalidation,
        /// By its publication's bind.
        Publication,
        /// After its bind, by a close the bind's hook makes.
        Installation,
    }
    let mut freed = Vec::new();
    for (exit, busy, moved) in [
        (Exit::Revalidation, false, false),
        (Exit::Revalidation, true, false),
        (Exit::Publication, true, false),
        (Exit::Installation, false, false),
        (Exit::Installation, true, false),
        (Exit::Revalidation, false, true),
        (Exit::Revalidation, true, true),
        (Exit::Publication, false, true),
        (Exit::Publication, true, true),
        (Exit::Installation, false, true),
        (Exit::Installation, true, true),
    ] {
        let context = format!("refused {exit:?}, gate busy {busy}, word moved {moved}");
        let storage = ready(2);
        let _cleanup = HookCleanup;
        let live_pool = storage.live_pool().unwrap();
        // SAFETY: the pool lives in the storage, which outlives every hook run and every hold below.
        let pool: &'static Pool = unsafe { &*std::ptr::from_ref(live_pool) };
        let k = key(1);
        let (slot, reserved) = match exit {
            Exit::Installation => {
                let buffers = arena();
                let mut dev = Device::new(&storage, &buffers);
                let mut fill = reserve(&storage, &k, 4, 20).unwrap();
                let slot = fill.id().slot_index();
                let reserved = live_pool.word(slot);
                dev.fill(&mut fill, &[1; SMALL]);
                assert!(fill.is_ready(&dev.volume), "{context}");
                // SAFETY: the closed flag lives in the storage, which outlives the hook's one run inside the publication below.
                let closed: &'static std::sync::atomic::AtomicBool =
                    unsafe { &*std::ptr::from_ref(storage.closed()) };
                super::publication::AFTER_BIND.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move || {
                        closed.store(true, Ordering::SeqCst);
                        move_incarnation(pool, slot, moved, busy);
                    }));
                });
                let refused = fill
                    .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                    .err();
                let held = release_moved_gate();
                assert_eq!(refused, Some(FillPublishError::Closed), "{context}");
                assert_eq!(held, busy, "{context}");
                assert!(
                    storage.is_closed(),
                    "{context}: premise: the bind ran its hook"
                );
                (slot, reserved)
            }
            Exit::Publication => {
                let buffers = arena();
                let mut dev = Device::new(&storage, &buffers);
                let mut fill = reserve(&storage, &k, 4, 20).unwrap();
                let slot = fill.id().slot_index();
                let reserved = live_pool.word(slot);
                dev.fill(&mut fill, &[1; SMALL]);
                assert!(fill.is_ready(&dev.volume), "{context}");
                move_incarnation(pool, slot, moved, busy);
                let mut spent = budget();
                let refused = fill
                    .publish(&mut dev.volume, u64::MAX, TRIES, &mut spent)
                    .err();
                let held = release_moved_gate();
                let expected = if busy {
                    FillPublishError::Contended
                } else {
                    FillPublishError::Superseded
                };
                assert_eq!(refused, Some(expected), "{context}");
                assert_eq!(held, busy, "{context}");
                assert_eq!(
                    spent.counters().hashes,
                    0,
                    "{context}: premise: the bind refused before the route's hash"
                );
                (slot, reserved)
            }
            Exit::Revalidation => {
                let attempt = begin(&storage, &k).unwrap();
                assert_eq!(invalidate(&storage, &k).unwrap().revoked, Some(1));
                let admitted = admit(&storage, 4, 20);
                let (head, claimed) = next_claim(&storage, &k);
                move_incarnation_before_revalidation(live_pool, head, moved, busy);
                let refused = attempt
                    .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget())
                    .err();
                let held = release_moved_gate();
                assert_eq!(refused, Some(FillReserveError::Superseded), "{context}");
                assert_eq!(held, busy, "{context}");
                assert_eq!(
                    slot_incarnation(&storage, head),
                    claimed + u32::from(moved),
                    "{context}: premise: the refusal follows the claim"
                );
                (head, 0)
            }
        };
        if !moved {
            // An intact slot under a free pool gate returns or retires at the
            // refusal, and one service pass frees it. Under a busy gate it
            // parks, and one pass frees a parked `Filling` slot and retires a
            // parked `Resident` one.
            let (at_exit, after_service) = match (exit, busy) {
                (Exit::Revalidation, false) => (FREE, FREE),
                (Exit::Revalidation | Exit::Publication, true) => (PARKED, FREE),
                (Exit::Publication, false) => {
                    unreachable!("{context}: an intact bind under a free gate publishes")
                }
                (Exit::Installation, false) => (RETIRED, FREE),
                (Exit::Installation, true) => (PARKED_RESIDENT, RETIRED),
            };
            conserved_at(&storage, slot, at_exit);
            conserved_after_service(&storage, slot, after_service);
            service(&storage);
            assert_eq!(
                records(&storage),
                [Record::Free, Record::Free],
                "{context}: sibling: an intact slot is disposed of and its record freed"
            );
            continue;
        }
        let planted = MOVE_WORD.with(Cell::get);
        if reserved != 0 {
            assert_eq!(
                planted as u32,
                (reserved as u32).wrapping_add(1),
                "{context}: premise: the incarnation was moved by one"
            );
        }
        let state = match exit {
            Exit::Installation => SlotState::Resident,
            Exit::Revalidation | Exit::Publication => SlotState::Filling,
        };
        let word = live_pool.word(slot);
        assert_eq!(
            (
                word as u32,
                word & (ABANDONED | super::word::STATE),
                live_pool.gate_state(slot).0
            ),
            (planted as u32, state.bits(), state),
            "{context}: premise: the refusal leaves the word naming the other incarnation, in its state and unflagged: {word:#x}, planted {planted:#x}"
        );
        service(&storage);
        if !matches!(
            records(&storage)[..],
            [
                Record::Occupied {
                    departed: false,
                    ..
                },
                Record::Free
            ]
        ) {
            freed.push((context, records(&storage)));
        }
    }
    assert!(
        freed.is_empty(),
        "the record must stay occupied while its slot is still charged: {freed:#?}"
    );
}

/// The slot word of a promised placement names another incarnation when the placement ends. The cancel's gated return finds the slot no longer describing the builder and the park changes no word that names another incarnation, so the slot is never disposed of: the record must stay occupied and undeparted while that slot is still charged, whether the placement is dropped or ended, with the pool gate free or busy. The siblings with the word intact end the same ways, and service frees their records.
#[test]
fn a_placement_ended_over_a_slot_word_naming_another_incarnation_keeps_its_record() {
    let mut freed = Vec::new();
    for moved in [false, true] {
        for (end, busy) in [
            ("drop", false),
            ("end", false),
            ("drop", true),
            ("end", true),
        ] {
            let context = format!("{end}, gate busy {busy}, word moved {moved}");
            let fills = [1];
            let index = crate::index::IndexConfig {
                fills: &fills,
                ..super::publish_tests::index_config(&[8], (1, 1), 1)
            };
            let body = super::geometry::EXTENT_PAYLOAD as usize + 1000;
            let mut volume = crate::storage::test_volume(256 * crate::storage::IO_UNIT, 8);
            volume.block_roots = 1;
            let storage = super::publish_tests::storage_from(
                &super::StorageConfig {
                    body_cap: body,
                    volume,
                    ..super::publish_tests::storage_config(8)
                },
                &index,
                TestPlatform::heap(super::publish_tests::PAGE),
            );
            let admitted = admit(&storage, 4, body);
            let placing = begin(&storage, &key(1))
                .unwrap()
                .promise_storage(admitted, Some(4), Some(body), &mut budget())
                .unwrap();
            let live_pool = storage.live_pool().unwrap();
            let slots: Vec<usize> = (0..8)
                .filter(|&slot| live_pool.gate_state(slot).0 == SlotState::Filling)
                .collect();
            assert_eq!(slots.len(), 1, "{context}: the promise holds one slot");
            let promised = live_pool.word(slots[0]);
            if moved {
                live_pool.edit_word(slots[0], |word| word.wrapping_add(1));
            }
            let planted = live_pool.word(slots[0]);
            let held = busy.then(|| live_pool.lock().unwrap());
            if end == "drop" {
                drop(placing);
            } else {
                placing.end();
            }
            drop(held);
            if !moved {
                service(&storage);
                assert_eq!(
                    records(&storage),
                    [Record::Free],
                    "{context}: sibling: an intact slot is disposed of and its record freed"
                );
                continue;
            }
            assert_eq!(
                (planted as u32, planted >> 32),
                ((promised as u32).wrapping_add(1), promised >> 32),
                "{context}: premise: only the incarnation was moved"
            );
            assert_eq!(
                (live_pool.word(slots[0]), live_pool.gate_state(slots[0]).0),
                (planted, SlotState::Filling),
                "{context}: premise: the end leaves a word that names another incarnation unchanged and filling"
            );
            service(&storage);
            if !matches!(
                records(&storage)[..],
                [Record::Occupied {
                    departed: false,
                    ..
                }]
            ) {
                freed.push((context, records(&storage)));
            }
        }
    }
    assert!(
        freed.is_empty(),
        "the record must stay occupied while its slot is still charged: {freed:#?}"
    );
}

const JOIN: u32 = 262_144;

fn joining(
    join: u32,
    body_cap: usize,
) -> (
    Storage<TestPlatform>,
    super::device::BufferArena<TestPlatform>,
) {
    let mut config = StorageConfig {
        body_cap,
        ..wide_config(8, 512)
    };
    config.volume.write_join = join;
    let buffers = super::volume_fixture::pools_on(
        TestPlatform::heap(4096),
        (72, join),
        (6, join),
        super::volume_fixture::maintenance_len(),
    );
    (wide_from(3, &config), buffers)
}

fn units_of(len: usize) -> usize {
    (header_bytes(len as u64, CHUNK) as usize + len).div_ceil(IO_UNIT)
}

fn first_difference(
    storage: &Storage<TestPlatform>,
    dev: &Device<'_, '_>,
    fill: &WritableFill<'_, '_, TestPlatform>,
    key: Key,
    payload: &[u8],
) -> Option<usize> {
    let built = record_bytes(storage, key, fill.id(), dev.volume.session(), &[], payload);
    let stored = extent(storage, &dev.control, locator_of(storage, fill));
    assert_eq!(stored.len(), built.len());
    (stored.iter().zip(&built)).position(|(stored, built)| stored != built)
}

fn write_ranges(control: &SimControl) -> Vec<(u64, u32)> {
    ranges_of(control, Operation::Write)
}

fn ranges_of(control: &SimControl, of: Operation) -> Vec<(u64, u32)> {
    let capture = control.capture();
    assert!(!capture.overflow, "premise: the capture holds every event");
    (capture.events.iter())
        .filter_map(|event| match event {
            super::device::sim::Captured::Submitted {
                operation, device, ..
            } if *operation == of => Some((device.start(), device.byte_len())),
            _ => None,
        })
        .collect()
}

fn offered_whole<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    buffers: &'a super::device::BufferArena<TestPlatform>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    payload: &[u8],
) -> (Vec<super::device::Buffer<'a>>, usize) {
    let first = fill.lends(&dev.volume).expect("the record lends");
    let fragments = cut(payload.len(), first);
    let (packets, pieces) = frames(buffers, payload, first, AROUND);
    let stated: Vec<u32> = pieces.iter().map(|(_, checksum)| *checksum).collect();
    let mut pieces = pieces.into_iter();
    let offered = fill.lend_offer(&mut dev.volume, &mut pieces, &mut ample_io());
    let taken = offered.unwrap_or_else(|(_, _, refusal)| panic!("the offer refused {refusal:?}"));
    for (range, checksum) in fragments.iter().zip(stated) {
        assert!(
            fill.verified(range.start as u64, checksum),
            "the piece at {}",
            range.start
        );
    }
    (packets, taken)
}

/// For EBS records over half of `JOIN`, `LIST_HOLDS` limits how many fragments the run reads in place. The fill copies the remaining fragments.
#[test]
fn a_record_over_half_the_join_leaves_an_ebs_volume_as_one_list_and_an_hdd_volume_copies_every_piece()
 {
    let at_half = (1..=JOIN as usize / 2)
        .rev()
        .find(|&len| units_of(len) == 32)
        .expect("a payload whose record fills 32 units");
    assert_eq!(
        (units_of(at_half + 1), units_of(253_888)),
        (33, 63),
        "premise: one byte more takes the record's 33rd unit"
    );
    let rows = [
        (1_000, false),
        (16_000, false),
        (45_000, false),
        (at_half, false),
        (at_half + 1, true),
        (241_011, true),
        (253_888, true),
    ];
    for hdd in [false, true] {
        let (storage, buffers) = joining(JOIN, 253_888);
        let _kind = hdd.then(|| {
            super::volume_fixture::OfKind::hold(|facts| facts.kind = crate::bind::DeviceKind::Hdd)
        });
        let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
        for (n, (len, over_half)) in rows.into_iter().enumerate() {
            let what = format!("hdd {hdd}, {len} bytes");
            let lists = over_half && !hdd;
            let k = key(n as u8 + 1);
            let payload = bytes(len, 300 + n as u64);
            let mut fill = reserve(&storage, &k, 0, len).unwrap();
            let fragments = cut(len, first_chunk_end(len).min(len));
            let lends = fill.lends(&dev.volume);
            assert_eq!(
                lends,
                (lists || hdd).then(|| fragments[0].len()),
                "{what}: the first fragment of a record that takes pieces"
            );
            let before = dev.volume.report();
            dev.control.clear_capture();
            super::writable::LENT.set((0, 0));
            let packets = match lends {
                Some(_) => offer_frames(&mut dev, &buffers, &mut fill, &payload, AROUND),
                None => {
                    let (volume, control) = (&mut dev.volume, &dev.control);
                    super::volume_fixture::receive_all(
                        &mut fill,
                        volume,
                        control,
                        &payload,
                        1 << 20,
                    );
                    Vec::new()
                }
            };
            dev.volume.flush_writes();
            settle(&mut dev.volume, &dev.control);
            let after = dev.volume.report();
            let first = super::volume_fixture::device_byte(&storage, locator_of(&storage, &fill));
            assert_eq!(
                write_ranges(&dev.control),
                [(first as u64, (units_of(len) * IO_UNIT) as u32)],
                "{what}: one command carries the header and the body"
            );
            assert_eq!(
                (
                    after.write_lists - before.write_lists,
                    after.write_lists_copied - before.write_lists_copied
                ),
                (u64::from(lists), 0),
                "{what}: the commands sent as a list, and the lists copied"
            );
            let listed = fragments.len().min(super::device::LIST_HOLDS);
            let tail: usize = fragments[listed..].iter().map(|range| range.len()).sum();
            let taken = match (lists, hdd) {
                (true, _) => (tail, listed),
                (false, true) => (len, 0),
                (false, false) => (0, 0),
            };
            assert_eq!(
                super::writable::LENT.get(),
                taken,
                "{what}: the bytes copied from pieces and the pieces read in place"
            );
            assert!(fill.is_ready(&dev.volume), "{what}");
            assert_eq!(
                first_difference(&storage, &dev, &fill, k, &payload),
                None,
                "{what}"
            );
            assert!(
                packets.iter().all(|packet| !packet.device_held()),
                "{what}: every reference returned at the command's terminal"
            );
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap();
            assert!(dev.read(&lease) == payload, "{what}");
            drop((lease, packets));
            retire_all(&storage, &[k]);
        }
    }
}

#[test]
fn an_open_run_leaves_ahead_of_a_lent_record_s_command_and_a_run_that_waits_keeps_that_command_staged()
 {
    let (storage, buffers) = joining(JOIN, 253_888);
    let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
    let (small, large) = (bytes(1_000, 41), bytes(241_011, 42));
    let (joined_key, lent_key) = (key(1), key(2));
    let mut joined = reserve(&storage, &joined_key, 0, small.len()).unwrap();
    dev.control.clear_capture();
    assert_eq!(
        joined.receive(&mut dev.volume, &small, &mut ample_io()),
        Ok(small.len())
    );
    assert_eq!(
        (dev.volume.waiting_runs(), write_ranges(&dev.control)),
        (1, vec![]),
        "premise: the small record stands in an open run"
    );
    let mut lent = reserve(&storage, &lent_key, 0, large.len()).unwrap();
    dev.volume.begin_write_turn(0, 0);
    let (packets, taken) = offered_whole(&mut dev, &buffers, &mut lent, &large);
    assert_eq!(taken, packets.len(), "every piece of the record is lent");
    let staged = lent.receive(&mut dev.volume, &[], &mut ample_io());
    assert_eq!(
        (
            staged,
            write_ranges(&dev.control),
            dev.volume.waiting_runs()
        ),
        (Err(ReceiveError::TableFull), vec![], 1),
        "a turn with no command left keeps the run, and the list stays staged behind it"
    );
    assert!(
        packets.iter().all(|packet| packet.device_held()),
        "the staged list keeps its references"
    );
    dev.volume.begin_write_turn(2, 0);
    assert_eq!(lent.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
    let at = |fill: &WritableFill<'_, '_, TestPlatform>| {
        super::volume_fixture::device_byte(&storage, locator_of(&storage, fill)) as u64
    };
    assert_eq!(
        write_ranges(&dev.control),
        [
            (at(&joined), IO_UNIT as u32),
            (at(&lent), (units_of(large.len()) * IO_UNIT) as u32)
        ],
        "the run's command is accepted ahead of the list's"
    );
    assert_eq!(dev.volume.report().write_lists, 1);
    settle(&mut dev.volume, &dev.control);
    for (fill, k, payload) in [(joined, joined_key, &small), (lent, lent_key, &large)] {
        assert!(fill.is_ready(&dev.volume));
        assert_eq!(first_difference(&storage, &dev, &fill, k, payload), None);
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert!(dev.read(&lease) == *payload);
    }
    drop(packets);
    retire_all(&storage, &[joined_key, lent_key]);
}

#[test]
fn a_refused_list_leaves_again_from_the_same_packets_or_by_the_copy_and_a_failed_one_ends_its_fill()
{
    for (n, arm) in ["busy", "unsupported", "failed"].into_iter().enumerate() {
        let (storage, buffers) = joining(JOIN, 253_888);
        let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
        let k = key(1);
        let payload = bytes(241_011, 50 + n as u64);
        let mut fill = reserve(&storage, &k, 0, payload.len()).unwrap();
        let (packets, taken) = offered_whole(&mut dev, &buffers, &mut fill, &payload);
        assert_eq!(taken, packets.len(), "{arm}: every piece is lent");
        let before = dev.volume.report();
        let held = |packets: &[super::device::Buffer<'_>]| {
            packets.iter().filter(|packet| packet.device_held()).count()
        };
        let sent = |dev: &Device<'_, '_>| {
            let report = dev.volume.report();
            (
                report.write_lists - before.write_lists,
                report.write_lists_copied - before.write_lists_copied,
                report.writes_refused - before.writes_refused,
            )
        };
        match arm {
            "busy" => {
                dev.control.refuse_next(queue_full());
                let refused = fill.receive(&mut dev.volume, &[], &mut ample_io());
                assert_eq!(
                    (refused, sent(&dev), held(&packets)),
                    (Err(ReceiveError::TableFull), (0, 0, 1), packets.len()),
                    "a full queue leaves the list staged with every reference"
                );
                assert_eq!(fill.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
                assert_eq!(
                    (sent(&dev), held(&packets)),
                    ((1, 0, 1), packets.len()),
                    "the second submit carries the same references as a list"
                );
            }
            "unsupported" => {
                dev.control.refuse_next(SubmitRefusal {
                    reason: RefusalReason::Unsupported,
                    code: None,
                });
                assert_eq!(fill.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
                assert_eq!(
                    (sent(&dev), held(&packets), dev.volume.waiting_runs()),
                    ((0, 1, 1), 0, 1),
                    "a drive that takes no list gets the record copied into a run"
                );
                dev.volume.flush_writes();
            }
            _ => {
                assert_eq!(fill.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
                let command = *write_tokens(&dev.control).last().unwrap();
                dev.control
                    .fault(command, Fault::Status(DeviceStatus::Kernel(-5)));
                settle(&mut dev.volume, &dev.control);
                assert_eq!(
                    (sent(&dev), held(&packets), fill.is_ready(&dev.volume)),
                    ((1, 0, 0), 0, false),
                    "the failed terminal returns every reference and the fill is not ready"
                );
                assert!(fill.progress(&dev.volume).failed);
                let published = fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget());
                assert_eq!(published.err(), Some(FillPublishError::Incomplete));
                assert!(candidates(&storage, &k).is_empty());
                continue;
            }
        }
        settle(&mut dev.volume, &dev.control);
        assert!(fill.is_ready(&dev.volume), "{arm}");
        assert_eq!(
            first_difference(&storage, &dev, &fill, k, &payload),
            None,
            "{arm}"
        );
        assert_eq!(held(&packets), 0, "{arm}: every reference returned");
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert!(dev.read(&lease) == payload, "{arm}");
        drop((lease, packets));
        retire_all(&storage, &[k]);
    }
}

#[test]
fn a_lent_record_s_one_command_names_nothing_before_its_terminal_and_no_read_takes_a_strict_subset_of_its_units()
 {
    const SHORT: u32 = 32_768;
    let (storage, buffers) = joining(SHORT, 20_000);
    let mut dev = Device::granting(&storage, &buffers, (SHORT, 8));
    dev.volume.lend_ahead(true);
    let len = (1..=20_000)
        .rev()
        .find(|&len| units_of(len) == 5)
        .expect("a payload whose record fills five units");
    let (k, payload) = (key(1), bytes(len, 61));
    let mut fill = reserve(&storage, &k, 0, len).unwrap();
    let first = fill
        .lends(&dev.volume)
        .expect("five units pass half of the join");
    let fragments = cut(len, first);
    let (packets, pieces) = frames(&buffers, &payload, first, AROUND);
    let stated: Vec<u32> = pieces.iter().map(|(_, checksum)| *checksum).collect();
    dev.control.clear_capture();
    let offered = fill.lend_offer(&mut dev.volume, &mut pieces.into_iter(), &mut ample_io());
    assert_eq!(
        offered.map_err(|(taken, _, refusal)| (taken, refusal)),
        Ok(3)
    );
    let locator = locator_of(&storage, &fill);
    let at = super::volume_fixture::device_byte(&storage, locator);
    assert_eq!(
        write_ranges(&dev.control),
        [(at as u64, 5 * IO_UNIT as u32)],
        "the header's page leaves in the one command of the body, ahead of the pieces' count"
    );
    assert!(
        !fill.is_ready(&dev.volume) && candidates(&storage, &k).is_empty(),
        "with the command at the device nothing names the record"
    );
    settle(&mut dev.volume, &dev.control);
    assert!(
        fill.progress(&dev.volume).is_ready() && !fill.is_ready(&dev.volume),
        "every unit landed and no piece is counted: the fill is not ready"
    );
    for (range, checksum) in fragments.iter().zip(stated) {
        assert!(fill.verified(range.start as u64, checksum));
    }
    assert!(fill.is_ready(&dev.volume));
    let whole = extent(&storage, &dev.control, locator);
    assert!(whole == record_bytes(&storage, k, fill.id(), SESSION, &[], &payload));
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    for landed in 0u32..32 {
        let mut media = vec![0xEE; 5 * IO_UNIT];
        for unit in (0..5).filter(|unit| landed >> unit & 1 == 1) {
            let bytes = unit * IO_UNIT..(unit + 1) * IO_UNIT;
            media[bytes.clone()].copy_from_slice(&whole[bytes]);
        }
        dev.control.write_device(at, &media);
        let delivered = super::volume_fixture::read_back(&mut dev.volume, &dev.control, &lease);
        if landed == 31 {
            assert_eq!(delivered.status, super::ReadStatus::Complete);
            assert!(delivered.bytes == payload);
            continue;
        }
        assert!(
            matches!(
                delivered.status,
                super::ReadStatus::HeaderMismatch(_) | super::ReadStatus::ChunkMismatch { .. }
            ),
            "units {landed:05b} of the command: {:?}",
            delivered.status
        );
        assert!(
            delivered.bytes.len() < len && payload.starts_with(&delivered.bytes),
            "units {landed:05b}: the read hands out checked chunks of the record alone"
        );
    }
    drop((lease, packets));
    retire_all(&storage, &[k]);
}

#[test]
fn the_largest_record_lends_from_a_pool_of_32_packets_and_returns_each_at_its_terminal() {
    let mut config = StorageConfig {
        body_cap: 253_888,
        ..wide_config(8, 512)
    };
    config.volume.write_join = JOIN;
    let buffers = super::volume_fixture::pools_on(
        TestPlatform::heap(4096),
        (32, JOIN),
        (6, JOIN),
        super::volume_fixture::maintenance_len(),
    );
    let storage = wide_from(3, &config);
    let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
    let (k, payload) = (key(1), bytes(253_888, 71));
    let mut fill = reserve(&storage, &k, 0, payload.len()).unwrap();
    let (packets, taken) = offered_whole(&mut dev, &buffers, &mut fill, &payload);
    assert_eq!(
        (packets.len(), taken),
        (32, 32),
        "the record's 32 fragments, each in a packet of its own"
    );
    let packet = super::device::PoolKind::ReadResponse;
    assert!(
        buffers.acquire(packet).is_err(),
        "the fragments hold the pool's last packet"
    );
    let held = |packets: &[super::device::Buffer<'_>]| {
        packets.iter().filter(|packet| packet.device_held()).count()
    };
    assert_eq!(
        held(&packets),
        31,
        "the run lists 31 references and the copied tail returned its own"
    );
    assert_eq!(fill.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
    settle(&mut dev.volume, &dev.control);
    assert_eq!((held(&packets), fill.is_ready(&dev.volume)), (0, true));
    assert_eq!(first_difference(&storage, &dev, &fill, k, &payload), None);
    drop(packets);
    let free: Vec<_> = (0..32)
        .map_while(|_| buffers.acquire(packet).ok())
        .collect();
    assert_eq!(free.len(), 32, "every packet is back in the pool");
    drop(free);
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert!(dev.read(&lease) == payload);
    drop(lease);
    retire_all(&storage, &[k]);
}

fn packet_of<'a>(
    buffers: &'a super::device::BufferArena<TestPlatform>,
    fragment: &[u8],
) -> super::device::Buffer<'a> {
    let mut packet = buffers
        .acquire(super::device::PoolKind::ReadResponse)
        .unwrap();
    packet.bytes_mut()[IO_UNIT..IO_UNIT + fragment.len()].copy_from_slice(fragment);
    packet
}

fn offer<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    packet: &super::device::Buffer<'a>,
    fragment: &[u8],
) -> Option<ReceiveError> {
    let range = packet.source(IO_UNIT..IO_UNIT + fragment.len()).unwrap();
    let piece = range.hold().unwrap();
    let checksum = Crc32c::detect().checksum(fragment);
    fill.lend(&mut dev.volume, piece, checksum, &mut ample_io())
        .err()
        .map(|(_, refusal)| refusal)
}

#[test]
fn a_lend_that_finds_no_free_write_buffer_hands_its_piece_back_and_takes_it_once_one_is_free() {
    let storage = wide(2, 8);
    let buffers = arena_with(8, 3);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.lend_ahead(true);
    let len = 2 * BUFFER as usize + 6000;
    let crc = Crc32c::detect();
    let (copied, lending) = (key(1), key(2));
    let (other, payload) = (bytes(len, 31), bytes(len, 32));
    let header = header_bytes(len as u64, CHUNK) as usize;
    let ends = [BUFFER as usize - header, 2 * BUFFER as usize - header];
    let free = || buffers.report(super::device::PoolKind::ReceiveWrite).free;
    let mut holder = reserve(&storage, &copied, 0, len).unwrap();
    let mut fill = reserve(&storage, &lending, 0, len).unwrap();
    let fragments = cut(len, fill.lends(&dev.volume).unwrap());
    let lengths: Vec<usize> = fragments.iter().map(|range| range.len()).collect();
    assert_eq!(
        (header, free(), &lengths[..]),
        (132, 3, &[8060, 8192, 8192, 8192, 6132][..]),
        "premise: one receive-write buffer more than the storage's two fills, and five fragments"
    );
    let before = super::volume_fixture::writes(&dev.control);
    let sent = |dev: &Device<'_, '_>| super::volume_fixture::writes(&dev.control) - before;
    assert_eq!(
        holder.receive(&mut dev.volume, &other[..ends[1] + 1], &mut ample_io()),
        Ok(ends[1] + 1)
    );
    assert_eq!(
        (free(), sent(&dev)),
        (0, 1),
        "premise: the other fill holds its first segment's buffer, the buffer of its second segment's command at the device and a third for the segment it began"
    );

    let first = &payload[fragments[0].clone()];
    let stated = crc.checksum(first);
    let packets: Vec<_> = (fragments.iter())
        .map(|range| packet_of(&buffers, &payload[range.clone()]))
        .collect();
    let source = packets[0].source(IO_UNIT..IO_UNIT + first.len()).unwrap();
    let piece = source.hold().unwrap();
    let offered = (piece.identity(), piece.span());
    let (back, refusal) = fill
        .lend(&mut dev.volume, piece, stated, &mut ample_io())
        .expect_err("a first piece with no buffer free for the fill's first segment");
    assert_eq!(
        (refusal, (back.identity(), back.span())),
        (ReceiveError::PoolExhausted, offered),
        "the first lend names the short pool and hands back the reference it was given"
    );
    drop(back);
    assert!(
        !packets[0].device_held(),
        "the fill kept no reference to the piece it refused"
    );
    assert_eq!(
        (fill.received(), sent(&dev), free()),
        (0, 1, 0),
        "the refused lend took no byte, sent no command and holds no buffer"
    );

    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        (free(), sent(&dev)),
        (1, 1),
        "the other fill's command ended and its buffer is free again"
    );
    let piece = source.hold().unwrap();
    let taken = fill.lend(&mut dev.volume, piece, stated, &mut ample_io());
    assert!(
        taken.is_ok(),
        "the fill takes the same piece once a buffer is free: {:?}",
        taken.err().map(|(_, refusal)| refusal)
    );
    assert!(fill.verified(0, stated));
    assert_eq!(
        (fill.received(), sent(&dev), free()),
        (lengths[0] as u64, 1, 0),
        "the first piece is copied behind the header into the first segment's buffer, which waits"
    );
    let second = &payload[fragments[1].clone()];
    assert_eq!(offer(&mut dev, &mut fill, &packets[1], second), None);
    assert!(fill.verified(fragments[1].start as u64, crc.checksum(second)));
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        (fill.received(), sent(&dev), free()),
        (ends[0] as u64, 1, 0),
        "the second piece ends the first segment, which stays staged: the fill sent no command and took no buffer"
    );

    let third = &payload[fragments[2].clone()];
    let stated = crc.checksum(third);
    let source = packets[2].source(IO_UNIT..IO_UNIT + third.len()).unwrap();
    let piece = source.hold().unwrap();
    let offered = (piece.identity(), piece.span());
    let (back, refusal) = fill
        .lend(&mut dev.volume, piece, stated, &mut ample_io())
        .expect_err("a piece that starts a command with no buffer free for it");
    assert_eq!(
        (refusal, (back.identity(), back.span())),
        (ReceiveError::PoolExhausted, offered),
        "a later lend names the short pool and hands back the reference it was given"
    );
    assert_eq!(
        (fill.received(), sent(&dev), free()),
        (ends[0] as u64, 1, 0),
        "the refused lend took no byte and sent no command"
    );
    assert_eq!(
        holder.receive(&mut dev.volume, &other[ends[1] + 1..], &mut ample_io()),
        Ok(len - ends[1] - 1)
    );
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        (free(), sent(&dev)),
        (2, 3),
        "the other fill's last segment and its first, sent last, ended and their buffers are free"
    );
    let taken = fill.lend(&mut dev.volume, back, stated, &mut ample_io());
    assert!(
        taken.is_ok(),
        "the fill takes the reference it handed back once a buffer is free: {:?}",
        taken.err().map(|(_, refusal)| refusal)
    );
    assert!(fill.verified(fragments[2].start as u64, stated));
    assert!(
        packets[2].device_held() && free() == 1,
        "the piece is lent, and the fill holds the buffer of its command"
    );
    for n in [3, 4] {
        let fragment = &payload[fragments[n].clone()];
        assert_eq!(
            offer(&mut dev, &mut fill, &packets[n], fragment),
            None,
            "fragment {n}"
        );
        assert!(fill.verified(fragments[n].start as u64, crc.checksum(fragment)));
        settle(&mut dev.volume, &dev.control);
    }
    assert_eq!(fill.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        (sent(&dev), free()),
        (6, 3),
        "the lending fill's three commands are out, its first segment's last, and every buffer is back"
    );
    assert!(
        packets.iter().all(|packet| !packet.device_held()),
        "every reference returned at its write's terminal"
    );
    assert_eq!(
        first_difference_from_the_encoded_record(&storage, &dev, &fill, lending, &payload),
        None,
        "the record that lands is the record the encoder builds"
    );
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert!(dev.read(&lease) == payload);
    assert_eq!(
        first_difference_from_the_encoded_record(&storage, &dev, &holder, copied, &other),
        None,
        "the fill that shared the pool stores its own record"
    );
    let shared = holder
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert!(dev.read(&shared) == other);
    drop((lease, shared, packets));
    retire_all(&storage, &[copied, lending]);
}

#[derive(Debug, Clone, Copy)]
struct RefusedList {
    sent_by_fragment: Option<usize>,
    record_span: (usize, usize),
    first_piece_lent: Option<usize>,
    commands_and_lists_before: (usize, u64),
    held_while_staged_or_out: &'static [bool],
    held_at_the_terminal: &'static [bool],
}

const REFUSED_LISTS: [RefusedList; 1] = [RefusedList {
    sent_by_fragment: Some(3),
    record_span: (16_384, 16_384),
    first_piece_lent: Some(2),
    commands_and_lists_before: (0, 0),
    held_while_staged_or_out: &[false, true, true, true],
    held_at_the_terminal: &[false, true, false, false],
}];

#[test]
fn a_list_the_drive_refuses_for_a_full_queue_stays_staged_with_its_references_and_goes_out_as_the_same_list()
 {
    let len = 2 * BUFFER as usize + 6000;
    let crc = Crc32c::detect();
    for (n, row) in REFUSED_LISTS.into_iter().enumerate() {
        let storage = wide(2, 8);
        let buffers = arena_with(8, 4);
        let mut dev = Device::new(&storage, &buffers);
        dev.volume.lend_ahead(true);
        let payload = bytes(len, 110 + n as u64);
        let k = key(1);
        let mut fill = reserve(&storage, &k, 0, len).unwrap();
        let locator = locator_of(&storage, &fill);
        let extent_len = locator.len_units() as usize * IO_UNIT;
        place(&storage, &dev.control, locator, &vec![0xEE; extent_len]);
        let session = dev.volume.session();
        let built = record_bytes(&storage, k, fill.id(), session, &[], &payload);
        let fragments = cut(len, fill.lends(&dev.volume).unwrap());
        assert_eq!(
            (fragments.len(), header_bytes(len as u64, CHUNK)),
            (5, 132),
            "premise: five fragments, whose chunks end at multiples of 8_192 record bytes"
        );
        let (start, span) = row.record_span;
        let said = format!("the list of record bytes {start}..{}", start + span);
        let reports = dev.volume.report();
        let before = super::volume_fixture::writes(&dev.control);
        let seen = |dev: &Device<'_, '_>, lent: &[super::device::Buffer<'_>]| {
            let report = dev.volume.report();
            let held: Vec<bool> = lent.iter().map(|packet| packet.device_held()).collect();
            (
                super::volume_fixture::writes(&dev.control) - before,
                report.write_lists - reports.write_lists,
                report.write_lists_copied - reports.write_lists_copied,
                dev.control.refused(super::device::sim::Origin::Script),
                held,
            )
        };
        let (commands, lists) = row.commands_and_lists_before;
        let staged = (commands, lists, 0, 1, row.held_while_staged_or_out.to_vec());
        let out = (
            commands + 1,
            lists + 1,
            0,
            1,
            row.held_while_staged_or_out.to_vec(),
        );
        let mut lent = Vec::new();
        let mut retried = false;
        for step in 0..=fragments.len() {
            let refuse = row.sent_by_fragment.unwrap_or(fragments.len()) == step;
            let untouched = extent(&storage, &dev.control, locator);
            if refuse {
                dev.control.refuse_next(queue_full());
            }
            if let Some(range) = fragments.get(step) {
                let fragment = &payload[range.clone()];
                let packet = packet_of(&buffers, fragment);
                assert_eq!(
                    offer(&mut dev, &mut fill, &packet, fragment),
                    None,
                    "{said}: the fill takes fragment {step}"
                );
                lent.push(packet);
                assert_eq!(
                    fill.submit_refused(),
                    refuse,
                    "{said}: fragment {step} leaves a segment staged only behind the refused submit"
                );
            } else {
                assert_eq!(
                    fill.receive(&mut dev.volume, &[], &mut ample_io()),
                    match refuse {
                        true => Err(ReceiveError::TableFull),
                        false => Ok(0),
                    },
                    "{said}: the empty offer behind the last fragment"
                );
            }
            if refuse {
                let units = fill.progress(&dev.volume).submitted_units as usize;
                settle(&mut dev.volume, &dev.control);
                assert_eq!(
                    seen(&dev, &lent),
                    staged,
                    "{said}: the refused list is no command, no copy, and its references stay with the fill"
                );
                assert!(
                    extent(&storage, &dev.control, locator) == untouched
                        && !fill.is_ready(&dev.volume),
                    "{said}: no byte of the refused list reached the media"
                );
                assert_eq!(
                    fill.receive(&mut dev.volume, &[], &mut ample_io()),
                    Ok(0),
                    "{said}: the next offer sends what stayed staged"
                );
                assert!(!fill.submit_refused(), "{said}");
                assert_eq!(
                    (
                        seen(&dev, &lent),
                        fill.progress(&dev.volume).submitted_units as usize - units
                    ),
                    (out.clone(), span / IO_UNIT),
                    "{said}: the retry is one list of the same units, whose lent pieces the drive holds by reference"
                );
                let token = *write_tokens(&dev.control)
                    .last()
                    .expect("the retry's command");
                let capture = dev.control.capture();
                let captured = capture.events.iter().find_map(|event| match *event {
                    super::device::sim::Captured::Submitted {
                        token: of,
                        operation: Operation::Write,
                        device,
                        host,
                        ..
                    } if of == token => Some((device.start(), device.byte_len(), host)),
                    _ => None,
                });
                let (at, _, host) = captured.expect("the device captured the retry's command");
                let device = super::volume_fixture::device_byte(&storage, locator) + start;
                assert_eq!(
                    (capture.overflow, captured.map(|(at, len, _)| (at, len))),
                    (false, Some((device as u64, span as u32))),
                    "{said}: the retry's device range is the refused list's ({at})"
                );
                if let Some(first) = row.first_piece_lent {
                    assert_eq!(
                        host,
                        lent[first].offset() + IO_UNIT,
                        "{said}: the command's first piece is the lent packet's memory"
                    );
                }
                dev.control.execute(token);
                let stored = extent(&storage, &dev.control, locator);
                assert!(
                    stored[start..start + span] == built[start..start + span]
                        && stored[..start] == untouched[..start]
                        && stored[start + span..] == untouched[start + span..],
                    "{said}: the command lands the encoder's bytes of its span and no other byte"
                );
                retried = true;
            }
            if let Some(range) = fragments.get(step) {
                let checksum = crc.checksum(&payload[range.clone()]);
                assert!(fill.verified(range.start as u64, checksum), "{said}");
            }
            settle(&mut dev.volume, &dev.control);
            if refuse {
                assert_eq!(
                    seen(&dev, &lent).4,
                    row.held_at_the_terminal,
                    "{said}: the list's terminal returns the references it carried"
                );
            }
        }
        assert!(retried, "{said}: premise: the row refused one list");
        assert!(
            fill.is_ready(&dev.volume) && lent.iter().all(|packet| !packet.device_held()),
            "{said}: every command ended well and every reference returned"
        );
        let stored = extent(&storage, &dev.control, locator);
        assert_eq!(
            (
                (0..built.len()).find(|&at| stored[at] != built[at]),
                dev.volume.report().write_lists_copied - reports.write_lists_copied,
            ),
            (None, 0),
            "{said}: the record is the encoder's under the volume's session, with no list copied"
        );
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert!(dev.read(&lease) == payload, "{said}");
        drop((lease, lent));
        retire_all(&storage, &[k]);
    }
}

const HISTORIES: u64 = 2048;

const KEPT_WORD_MIN: usize = 4096;

const ROOM_FOR_A_HOLD: usize = 240;

const DRAWN_LENGTHS: [usize; 8] = [
    5_000, 12_000, 16_264, 20_000, 32_640, 38_768, 45_000, 49_016,
];

#[derive(Debug, Clone, Copy, PartialEq)]
enum When {
    AtOnce,
    Later(usize),
    Terminal,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Wrong {
    Altered,
    Refuted,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ended {
    Abort,
    Fail,
    Drop,
    Publish,
}

#[derive(Debug)]
struct Drawn {
    seed: u64,
    ahead: bool,
    len: usize,
    earlier: Option<usize>,
    when: Vec<When>,
    wrong: Option<(usize, Wrong)>,
    fault: Option<(usize, Fault)>,
    holds: u64,
    steps: Vec<u64>,
    settled: bool,
    ended: Ended,
    order: u64,
    roomy: bool,
    next_same_key: bool,
    next_lent: bool,
    next_len: usize,
}

impl Drawn {
    fn of(seed: u64) -> Self {
        let mut rng = SplitMix64::new(seed ^ 0x1E7D_A4EA_D0F1_1150);
        let class = rng.below(DRAWN_LENGTHS.len() as u64) as usize;
        let len = DRAWN_LENGTHS[class];
        let first = (CHUNK - header_bytes(len as u64, CHUNK)) as usize;
        let pieces = cut(len, first).len() as u64;
        let mut when: Vec<When> = (0..pieces)
            .map(|_| match rng.below(10) {
                0..=3 => When::AtOnce,
                4..=6 => When::Later(1 + rng.below(3) as usize),
                _ => When::Terminal,
            })
            .collect();
        if rng.below(6) == 0 {
            when[rng.below(pieces) as usize] = When::Never;
        }
        let wrong = (rng.below(3) == 0).then(|| {
            let how = [Wrong::Altered, Wrong::Refuted][rng.below(2) as usize];
            (rng.below(pieces) as usize, how)
        });
        let fault = (rng.below(4) == 0).then(|| {
            let kinds = [
                Fault::Status(DeviceStatus::Kernel(-5)),
                Fault::Short { units: 1 },
                Fault::TornWrite { sectors: 1 },
            ];
            (
                [0, 0, 1, 1, 2, 3][rng.below(6) as usize],
                kinds[rng.below(3) as usize],
            )
        });
        let holds = if rng.below(4) == 0 { 0 } else { rng.below(16) };
        let steps = (0..pieces).map(|_| rng.below(3)).collect();
        let ended = match rng.below(8) {
            0 => Ended::Abort,
            1 => Ended::Fail,
            2 => Ended::Drop,
            _ => Ended::Publish,
        };
        let next_len = match rng.below(3) {
            0 => DRAWN_LENGTHS[rng.below(class as u64 + 1) as usize],
            _ => len,
        };
        Self {
            seed,
            ahead: rng.below(2) == 1,
            len,
            earlier: (rng.below(2) == 1).then(|| [3_000, 20_000][rng.below(2) as usize]),
            when,
            wrong,
            fault,
            holds,
            steps,
            settled: rng.below(2) == 1,
            ended,
            order: rng.next_u64(),
            roomy: rng.below(4) == 0,
            next_same_key: rng.below(2) == 1,
            next_lent: rng.below(2) == 1,
            next_len,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Sent {
    token: CommandToken,
    at: usize,
    len: usize,
}

fn commands_in(
    storage: &Storage<TestPlatform>,
    control: &SimControl,
    locator: ExtentLocator,
) -> Vec<Sent> {
    let start = super::volume_fixture::device_byte(storage, locator) as u64;
    let end = start + u64::from(locator.len_units()) * IO_UNIT as u64;
    super::owner_fixture::captured_writes_from(&control.capture(), start)
        .filter(|(_, range)| range.start() < end)
        .map(|(token, range)| Sent {
            token,
            at: (range.start() - start) as usize,
            len: range.byte_len() as usize,
        })
        .collect()
}

fn at_the_device(control: &SimControl, sent: &[Sent]) -> Vec<CommandToken> {
    let held = control.held();
    (sent.iter().map(|command| command.token))
        .filter(|token| held.iter().any(|command| command.token == *token))
        .collect()
}

fn over(sent: &[Sent], header: usize, piece: &std::ops::Range<usize>) -> Vec<CommandToken> {
    (sent.iter())
        .filter(|command| covers(command, header, piece))
        .map(|command| command.token)
        .collect()
}

fn altered(fragment: &[u8]) -> Vec<u8> {
    let mut bytes = fragment.to_vec();
    bytes[17 % fragment.len()] ^= 0x40;
    bytes
}

fn stored<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    k: &Key,
) -> Option<Vec<u8>> {
    let mut reader = storage.register().expect("a reader registers");
    match lookup(&mut reader, k, RETRIES) {
        Ok(lease) => Some(dev.read(&lease)),
        Err(super::LookupError::Missing) => None,
        Err(error) => panic!("a lookup ended {error:?}"),
    }
}

struct Checked {
    next: usize,
    failed: bool,
}

struct Due<'h> {
    draws: &'h Drawn,
    control: &'h SimControl,
    sent: &'h [Sent],
    pieces: &'h [std::ops::Range<usize>],
    lent: usize,
    forced: bool,
}

impl Due<'_> {
    fn is(&self, piece: usize) -> bool {
        let header = header_bytes(self.draws.len as u64, CHUNK) as usize;
        let over = over(self.sent, header, &self.pieces[piece]);
        let out = at_the_device(self.control, self.sent);
        let waits = over.iter().any(|token| out.contains(token));
        match self.draws.when[piece] {
            When::AtOnce => true,
            When::Later(lends) => self.forced || piece + lends < self.lent,
            When::Terminal => !waits && (self.forced || !over.is_empty()),
            When::Never => false,
        }
    }
}

fn give_checks(
    fill: &mut WritableFill<'_, '_, TestPlatform>,
    payload: &[u8],
    due: &Due<'_>,
    checked: &mut Checked,
) {
    let crc = Crc32c::detect();
    let draws = due.draws;
    while checked.next < due.lent && !checked.failed && due.is(checked.next) {
        let piece = checked.next;
        let range = due.pieces[piece].clone();
        let (place, truth) = (range.start as u64, crc.checksum(&payload[range.clone()]));
        match draws.wrong {
            Some((at, how)) if at == piece => {
                match how {
                    Wrong::Altered => assert!(
                        !fill.verified(place, crc.checksum(&altered(&payload[range]))),
                        "{draws:?}: piece {piece}'s altered bytes have another crc32c than the record's word, so the fill counts no piece"
                    ),
                    Wrong::Refuted => fill.refuted(),
                }
                assert!(
                    !fill.verified(place, truth),
                    "{draws:?}: a refuted fill counts no piece, piece {piece} under its stated crc32c included"
                );
                checked.failed = true;
            }
            _ => {
                assert!(
                    fill.verified(place, truth),
                    "{draws:?}: the fill counts piece {piece} at its place under the crc32c of its bytes"
                );
                checked.next += 1;
            }
        }
    }
}

struct Seen {
    sent: Vec<Sent>,
    held: Vec<CommandToken>,
    faulted: Option<CommandToken>,
}

fn note_commands(
    storage: &Storage<TestPlatform>,
    control: &SimControl,
    locator: ExtentLocator,
    draws: &Drawn,
    seen: &mut Seen,
) -> usize {
    let known = seen.sent.len();
    seen.sent = commands_in(storage, control, locator);
    for (ordinal, command) in seen.sent.iter().enumerate().skip(known) {
        if let Some((at, fault)) = draws.fault
            && at == ordinal
        {
            let fault = match fault {
                Fault::Short { .. } if command.len == IO_UNIT => {
                    Fault::Status(DeviceStatus::Kernel(-5))
                }
                fault => fault,
            };
            if control.try_fault(command.token, fault).is_err() {
                control.fault(command.token, Fault::Status(DeviceStatus::Kernel(-5)));
            }
            seen.faulted = Some(command.token);
        }
        if (draws.holds >> ordinal) & 1 == 1 {
            control.hold(command.token);
            seen.held.push(command.token);
        }
    }
    known
}

fn header_in_its_order(
    storage: &Storage<TestPlatform>,
    control: &SimControl,
    locator: ExtentLocator,
    fresh: &[u8],
    (seen, whole_body): (&Seen, bool),
    draws: &Drawn,
) -> bool {
    let header = seen.sent.iter().position(|command| command.at == 0);
    assert!(
        header.is_none_or(|at| draws.ahead && whole_body && at + 1 == seen.sent.len()),
        "{draws:?}: with a piece owed or the fill refuted, the header's command left on a volume that does not send ahead, ahead of a payload byte, or ahead of a payload command: {:?}",
        seen.sent
    );
    assert!(
        header.is_some() || extent(storage, control, locator)[..IO_UNIT] == fresh[..IO_UNIT],
        "{draws:?}: the header's unit on the media changed with no command sent over it"
    );
    header.is_some()
}

fn no_command_left_over_an_owed_piece(
    draws: &Drawn,
    pieces: &[std::ops::Range<usize>],
    counted: usize,
    new: &[Sent],
) {
    let header = header_bytes(draws.len as u64, CHUNK) as usize;
    for command in new {
        let owed = (pieces.iter().enumerate().skip(counted))
            .find(|(_, piece)| covers(command, header, piece));
        assert!(
            draws.ahead || owed.is_none(),
            "{draws:?}: on a volume that does not lend ahead, {command:?} left while a piece of it was owed: {owed:?}, with {counted} pieces counted"
        );
    }
}

fn covers(command: &Sent, header: usize, piece: &std::ops::Range<usize>) -> bool {
    header + piece.start < command.at + command.len && command.at < header + piece.end
}

fn units_at(at: ExtentLocator) -> (u64, u32) {
    (at.start_unit(), at.len_units())
}

#[derive(Debug, Default)]
struct Told {
    ahead: usize,
    failed_check: usize,
    refused_at_lend: usize,
    owed_at_end: usize,
    device_fault: usize,
    held_at_end: usize,
    referenced: usize,
    published: usize,
    same_extent: usize,
    other_places: usize,
    late_terminal: usize,
    header_ahead: usize,
    held: usize,
    kept: usize,
}

fn lent_history(draws: &Drawn, told: &mut Told) {
    let crc = Crc32c::detect();
    let header = |len: usize| header_bytes(len as u64, CHUNK) as usize;
    let units = |len: usize| (header(len) + len).div_ceil(IO_UNIT);
    let (first_units, next_units) = (units(draws.len), units(draws.next_len));
    let spare = match (draws.roomy, draws.fault) {
        (false, _) => 0,
        (true, None) => next_units,
        (true, Some(_)) => ROOM_FOR_A_HOLD,
    };
    let taken = draws.earlier.map_or(0, units) + first_units + spare + 1;
    let ballast_units = 14_usize.saturating_sub(taken);
    let storage = wide_over(4, 8, taken + ballast_units);
    let buffers = arena_with(24, 12);
    let mut dev = {
        let _run = super::device::sim::Run::hold(draws.seed);
        Device::new(&storage, &buffers)
    };
    dev.volume.lend_ahead(draws.ahead);
    let k = key(1);
    let old = draws.earlier.map(|len| bytes(len, draws.seed ^ 0x0E));
    if let Some(old) = &old {
        let mut fill =
            reserve(&storage, &k, 0, old.len()).expect("premise: the earlier version is reserved");
        dev.fill(&mut fill, old);
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .expect("premise: the earlier version publishes");
        assert!(
            dev.read(&lease) == *old,
            "{draws:?}: premise: the earlier version reads its bytes"
        );
        drop(lease);
        service(&storage);
    }
    let payload = bytes(draws.len, draws.seed ^ 0xF1);
    let version = crate::storage::CacheVersion(1);
    let mut fill =
        reserve_at(&storage, &k, version, 0, draws.len).expect("premise: the upload is reserved");
    let (slot, locator) = (fill.id().slot_index(), locator_of(&storage, &fill));
    let ballast = (ballast_units > 0).then(|| {
        let body = (ballast_units - 1) * IO_UNIT + 1;
        (storage.reserve(Some(0), Some(body), &mut budget()))
            .expect("premise: the ballast is reserved")
    });
    assert_eq!(
        partition(&storage).0.free,
        (spare + 1) * IO_UNIT,
        "{draws:?}: premise: the successor's room and the clean reserve alone stay free"
    );
    let fresh = extent(&storage, &dev.control, locator);
    let before = &fresh[..];
    let first = fill.lends(&dev.volume).expect("premise: the fill lends");
    let pieces = cut(draws.len, first);
    assert_eq!(
        (pieces.len(), locator.len_units() as usize),
        (draws.when.len(), first_units),
        "{draws:?}: premise: the draw counted the record's pieces and units"
    );
    let whole = commands_of(draws.len);
    let mut seen = Seen {
        sent: Vec::new(),
        held: Vec::new(),
        faulted: None,
    };
    let mut checked = Checked {
        next: 0,
        failed: false,
    };
    let (mut lent, mut by_reference) = (Vec::new(), Vec::new());
    let mut out = Vec::with_capacity(16);
    'lends: for (piece, range) in pieces.iter().enumerate() {
        let truth = &payload[range.clone()];
        let body = match draws.wrong {
            Some((at, Wrong::Altered)) if at == piece => altered(truth),
            _ => truth.to_vec(),
        };
        let mut packet = buffers
            .acquire(super::device::PoolKind::ReadResponse)
            .expect("a packet for the piece");
        packet.bytes_mut()[IO_UNIT..IO_UNIT + body.len()].copy_from_slice(&body);
        let mut forced = false;
        let short = body != truth && body.len() < KEPT_WORD_MIN;
        for round in 0.. {
            assert!(
                round < 32,
                "{draws:?}: the fill takes piece {piece} within its rounds"
            );
            let counted = checked.next;
            let source = packet.source(IO_UNIT..IO_UNIT + body.len());
            let held = source
                .expect("a range of the packet")
                .hold()
                .expect("a reference to the packet");
            let offered = fill.lend(&mut dev.volume, held, crc.checksum(truth), &mut ample_io());
            let refusal = offered.err().map(|(_, refusal)| refusal);
            let known = note_commands(&storage, &dev.control, locator, draws, &mut seen);
            no_command_left_over_an_owed_piece(draws, &pieces, counted, &seen.sent[known..]);
            match refusal {
                None if short => panic!(
                    "{draws:?}: the fill took piece {piece} of {} bytes, whose bytes differ from the crc32c stated for it",
                    body.len()
                ),
                None => break,
                Some(ReceiveError::Refuted) if short => {
                    let place = range.start as u64;
                    assert!(
                        !packet.device_held()
                            && !fill.verified(place, crc.checksum(&body))
                            && !fill.verified(place, crc.checksum(truth)),
                        "{draws:?}: the refused piece {piece} came back and counts under no crc32c"
                    );
                    let early = (&seen, false);
                    header_in_its_order(&storage, &dev.control, locator, before, early, draws);
                    checked.failed = true;
                    told.refused_at_lend += 1;
                    break 'lends;
                }
                Some(ReceiveError::TableFull | ReceiveError::PoolExhausted) => {
                    if round >= 4 && !seen.held.is_empty() {
                        dev.control.release(seen.held.remove(0));
                    }
                    step(&mut dev.volume, &dev.control, &mut out);
                    out.clear();
                }
                Some(ReceiveError::Owed) if !draws.ahead && !forced && counted < lent.len() => {
                    forced = true;
                    let due = Due {
                        draws,
                        control: &dev.control,
                        sent: &seen.sent,
                        pieces: &pieces,
                        lent: lent.len(),
                        forced,
                    };
                    give_checks(&mut fill, &payload, &due, &mut checked);
                    if checked.failed || checked.next < lent.len() {
                        break 'lends;
                    }
                }
                Some(refusal) => panic!("{draws:?}: the fill refused piece {piece}: {refusal:?}"),
            }
        }
        by_reference.push(packet.device_held());
        lent.push(packet);
        let early = (&seen, lent.len() == pieces.len());
        header_in_its_order(&storage, &dev.control, locator, before, early, draws);
        for turn in 0..=draws.steps[piece] {
            let due = Due {
                draws,
                control: &dev.control,
                sent: &seen.sent,
                pieces: &pieces,
                lent: lent.len(),
                forced: false,
            };
            give_checks(&mut fill, &payload, &due, &mut checked);
            if checked.failed {
                break 'lends;
            }
            if turn < draws.steps[piece] {
                step(&mut dev.volume, &dev.control, &mut out);
                out.clear();
            }
        }
    }
    if draws.ahead && lent.len() == pieces.len() && !checked.failed && !fill.submit_refused() {
        assert_eq!(
            seen.sent.len(),
            whole,
            "{draws:?}: on a volume that lends ahead every command, the header's last, left with the last piece"
        );
    }
    for round in 0.. {
        assert!(
            round < 64,
            "{draws:?}: every check that comes is given within the rounds"
        );
        let due = Due {
            draws,
            control: &dev.control,
            sent: &seen.sent,
            pieces: &pieces,
            lent: lent.len(),
            forced: true,
        };
        give_checks(&mut fill, &payload, &due, &mut checked);
        let owed = checked.next < lent.len();
        if checked.failed || !owed || draws.when[checked.next] == When::Never {
            break;
        }
        for token in over(&seen.sent, header(draws.len), &pieces[checked.next]) {
            dev.control.release(token);
            seen.held.retain(|held| *held != token);
        }
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    let commands = seen.sent.len();
    for round in 0.. {
        assert!(
            round < 32,
            "{draws:?}: the offer behind the last check ends within its rounds"
        );
        let counted = checked.next;
        let offered = fill.receive(&mut dev.volume, &[], &mut ample_io());
        let known = note_commands(&storage, &dev.control, locator, draws, &mut seen);
        no_command_left_over_an_owed_piece(draws, &pieces, counted, &seen.sent[known..]);
        match offered {
            Ok(0) if !checked.failed => break,
            Err(ReceiveError::Refuted) if checked.failed => break,
            Err(ReceiveError::Owed) if !draws.ahead && counted < lent.len() => break,
            Err(ReceiveError::TableFull | ReceiveError::PoolExhausted) => {
                if round >= 4 && !seen.held.is_empty() {
                    dev.control.release(seen.held.remove(0));
                }
                step(&mut dev.volume, &dev.control, &mut out);
                out.clear();
            }
            other => panic!(
                "{draws:?}: the offer behind the last check gave {other:?}, with {counted} of {} pieces counted and failed {}",
                lent.len(),
                checked.failed
            ),
        }
    }
    if let Some(range) = pieces.get(lent.len()).filter(|_| checked.failed) {
        let fragment = &payload[range.clone()];
        let mut packet = buffers
            .acquire(super::device::PoolKind::ReadResponse)
            .expect("a packet for the piece");
        packet.bytes_mut()[IO_UNIT..IO_UNIT + fragment.len()].copy_from_slice(fragment);
        let source = packet.source(IO_UNIT..IO_UNIT + fragment.len());
        let held = source
            .expect("a range of the packet")
            .hold()
            .expect("a reference to the packet");
        let refused = fill.lend(
            &mut dev.volume,
            held,
            crc.checksum(fragment),
            &mut ample_io(),
        );
        assert_eq!(
            (
                refused.err().map(|(_, refusal)| refusal),
                packet.device_held()
            ),
            (Some(ReceiveError::Refuted), false),
            "{draws:?}: a refuted fill takes no further piece and keeps no reference to it"
        );
        note_commands(&storage, &dev.control, locator, draws, &mut seen);
    }
    let complete = !checked.failed && checked.next == pieces.len();
    if checked.failed {
        assert_eq!(
            seen.sent.len(),
            commands,
            "{draws:?}: a refuted fill sends no command"
        );
    }
    if complete {
        assert_eq!(
            (
                seen.sent.len(),
                seen.sent.iter().map(|command| command.len).sum::<usize>(),
                seen.sent.last().map(|command| command.at)
            ),
            (whole, first_units * IO_UNIT, Some(0)),
            "{draws:?}: with every check counted the offer sends every command, the header's last, and they tile the extent"
        );
    } else {
        let early = (&seen, lent.len() == pieces.len());
        let sent = header_in_its_order(&storage, &dev.control, locator, before, early, draws);
        told.header_ahead += usize::from(sent);
    }
    if draws.settled {
        for token in seen.held.drain(..) {
            dev.control.release(token);
        }
        settle(&mut dev.volume, &dev.control);
    } else {
        for _ in 0..draws.order % 3 {
            step(&mut dev.volume, &dev.control, &mut out);
            out.clear();
        }
    }
    let mut waiting = at_the_device(&dev.control, &seen.sent);
    let ready = complete && waiting.is_empty() && seen.faulted.is_none();
    assert_eq!(
        fill.is_ready(&dev.volume),
        ready,
        "{draws:?}: an upload is ready exactly when every piece is counted and every command ended written: counted {} of {}, failed {}, at the device {waiting:?}, faulted {:?}",
        checked.next,
        pieces.len(),
        checked.failed,
        seen.faulted
    );
    if !complete {
        let early = (&seen, lent.len() == pieces.len());
        header_in_its_order(&storage, &dev.control, locator, before, early, draws);
    }
    let published = match draws.ended {
        Ended::Publish => {
            let result = fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget());
            match (result, ready) {
                (Ok(lease), true) => Some(lease),
                (Err(FillPublishError::Incomplete), false) => None,
                (other, _) => panic!(
                    "{draws:?}: with ready {ready} the publication gave {:?}",
                    other.map(|_| "a lease")
                ),
            }
        }
        Ended::Abort => {
            fill.abort();
            None
        }
        Ended::Fail => {
            fill.fail(super::row::FillFailure::DeviceError);
            None
        }
        Ended::Drop => {
            drop(fill);
            None
        }
    };
    told.ahead += usize::from(draws.ahead);
    told.failed_check += usize::from(checked.failed);
    told.owed_at_end += usize::from(!checked.failed && checked.next < lent.len());
    told.device_fault += usize::from(seen.faulted.is_some());
    if let Some(lease) = published {
        assert!(
            dev.read(&lease) == payload,
            "{draws:?}: an upload whose every check is true and every command written reads its own bytes"
        );
        drop(lease);
        assert!(
            stored(&storage, &mut dev, &k).as_deref() == Some(&payload[..]),
            "{draws:?}: a lookup finds the published upload's bytes"
        );
        settle(&mut dev.volume, &dev.control);
        assert!(
            lent.iter().all(|buffer| !buffer.device_held()),
            "{draws:?}: every reference returned behind the published upload's last terminal"
        );
        told.published += 1;
        drop((lent, ballast));
        retire_all(&storage, &[k]);
        return;
    }
    assert!(
        stored(&storage, &mut dev, &k) == old,
        "{draws:?}: behind the upload's end a lookup of its key finds the earlier version's bytes or nothing"
    );
    service(&storage);
    waiting = at_the_device(&dev.control, &seen.sent);
    told.held_at_end += usize::from(!waiting.is_empty());
    let next_key = if draws.next_same_key { k } else { key(2) };
    let body = bytes(draws.next_len, draws.seed ^ 0x2E);
    let next_version = crate::storage::CacheVersion(2);
    let mut order = SplitMix64::new(draws.order);
    let (mut next, mut next_lease, mut next_lent) = (None, None, Vec::new());
    let (place, failed) = (units_at(locator), seen.faulted.is_some());
    let apart = |other: (u64, u32)| {
        other.0 >= place.0 + u64::from(place.1) || place.0 >= other.0 + u64::from(other.1)
    };
    let mut referenced = false;
    while !waiting.is_empty() {
        let pass = (storage.service(&mut WorkBudget::new(1 << 12))).expect("a service pass");
        assert_eq!(
            (pass.held, refs(&storage, slot)),
            (1, 1),
            "{draws:?}: the ended upload's extent stays held and its right counted while {waiting:?} are at the device"
        );
        for (piece, buffer) in lent.iter().enumerate() {
            let commands = over(&seen.sent, header(draws.len), &pieces[piece]);
            if by_reference[piece] && commands.iter().any(|token| waiting.contains(token)) {
                assert!(
                    buffer.device_held(),
                    "{draws:?}: piece {piece}, lent by reference, stays with the device to its command's terminal"
                );
                referenced = true;
            }
        }
        if next.is_none() && next_lease.is_none() {
            match reserve_at(&storage, &next_key, next_version, 0, draws.next_len) {
                Err(FillReserveError::CleanReserve) if !draws.roomy => {
                    service(&storage);
                }
                Ok(granted) if draws.roomy => {
                    let other = locator_of(&storage, &granted);
                    assert!(
                        apart(units_at(other)),
                        "{draws:?}: a reservation took units of an extent whose commands {waiting:?} are at the device"
                    );
                    told.other_places += 1;
                    next = Some(granted);
                }
                other => panic!(
                    "{draws:?}: with the ended upload's commands at the device a reservation gave {:?}",
                    other.map(|_| "a fill")
                ),
            }
        }
        if waiting.len() == 1
            && let Some(mut granted) = next.take()
        {
            next_lent = fill_next(&mut dev, &buffers, &mut granted, &body, draws.next_lent);
            let lease = granted
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap_or_else(|refusal| {
                    panic!("{draws:?}: the next object's publication was refused {refusal:?}")
                });
            next_lease = Some(lease);
            told.late_terminal += 1;
        }
        let token = waiting[order.below(waiting.len() as u64) as usize];
        dev.control.release(token);
        for round in 0.. {
            assert!(
                round < 64,
                "{draws:?}: a released command ends within the rounds"
            );
            step(&mut dev.volume, &dev.control, &mut out);
            out.clear();
            waiting = at_the_device(&dev.control, &seen.sent);
            if !waiting.contains(&token) {
                break;
            }
        }
    }
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        refs(&storage, slot),
        0,
        "{draws:?}: the last terminal releases the ended upload's right"
    );
    assert!(
        lent.iter().all(|buffer| !buffer.device_held()),
        "{draws:?}: every reference returned behind the ended upload's last terminal"
    );
    (storage.service(&mut WorkBudget::new(1 << 12))).expect("a service pass");
    service(&storage);
    if next_lease.is_none() {
        let room = match next.is_some() {
            true => spare - next_units,
            false => spare,
        };
        let back = if failed { 0 } else { first_units };
        assert_eq!(
            partition(&storage).0.free,
            (back + 1 + room) * IO_UNIT,
            "{draws:?}: behind the last terminal a service pass returns every unit of the ended upload, or none where a command failed"
        );
    }
    if failed {
        let (holds, _) = write_holds(&storage);
        let report = storage.pool_report().expect("a live storage");
        let held = holds == [(place.0, u64::from(place.1))];
        assert_eq!(
            (report.kept_units, report.holds_refused),
            if held {
                (0, 0)
            } else {
                (u64::from(place.1), 1)
            },
            "{draws:?}: the whole record of the failed command is held, or kept where the hold set refuses it: {holds:?}"
        );
        assert_eq!(
            held, draws.roomy,
            "{draws:?}: the hold set takes the record where the volume has room for it"
        );
        told.held += usize::from(held);
        told.kept += usize::from(!held);
        if !held {
            let refused = reserve_at(&storage, &next_key, next_version, 0, 1).err();
            assert_eq!(
                refused,
                Some(FillReserveError::WritesFailed),
                "{draws:?}: behind a kept record the volume takes no fill"
            );
            assert!(
                stored(&storage, &mut dev, &k) == old,
                "{draws:?}: the ended upload's key reads its earlier version's bytes or nothing"
            );
            drop((lent, next_lent, ballast));
            retire_all(&storage, &[k]);
            return;
        }
    }
    let lease = match next_lease {
        Some(lease) => lease,
        None => {
            let mut granted = next.unwrap_or_else(|| {
                let granted = reserve_at(&storage, &next_key, next_version, 0, draws.next_len)
                    .unwrap_or_else(|refusal| {
                        panic!("{draws:?}: behind the last terminal the next object's reservation was refused {refusal:?}")
                    });
                let again = locator_of(&storage, &granted);
                assert!(
                    !failed || apart(units_at(again)),
                    "{draws:?}: the next object took a unit of the record whose command failed: {again:?} beside {locator:?}"
                );
                assert!(
                    draws.roomy || !apart(units_at(again)),
                    "{draws:?}: the next object took none of the ended upload's units: {again:?} beside {locator:?}"
                );
                assert!(
                    draws.roomy || next_units != first_units || units_at(again) == units_at(locator),
                    "{draws:?}: the next object of the same units did not take the ended upload's extent: {again:?} beside {locator:?}"
                );
                told.same_extent += usize::from(units_at(again) == units_at(locator));
                granted
            });
            next_lent = fill_next(&mut dev, &buffers, &mut granted, &body, draws.next_lent);
            granted
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap_or_else(|refusal| {
                    panic!("{draws:?}: the next object's publication was refused {refusal:?}")
                })
        }
    };
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        dev.control.outstanding(),
        0,
        "{draws:?}: premise: every command of both uploads ended"
    );
    assert!(
        dev.read(&lease) == body,
        "{draws:?}: the next object reads its own bytes behind every command of both uploads"
    );
    drop(lease);
    assert!(
        stored(&storage, &mut dev, &next_key).as_deref() == Some(&body[..]),
        "{draws:?}: a lookup of the next object's key finds its bytes"
    );
    assert!(
        next_key == k || stored(&storage, &mut dev, &k) == old,
        "{draws:?}: the ended upload's key still reads its earlier version's bytes or nothing"
    );
    told.referenced += usize::from(referenced);
    drop((lent, next_lent, ballast));
    retire_all(&storage, &[k, next_key]);
}

fn fill_next<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    buffers: &'a super::device::BufferArena<TestPlatform>,
    next: &mut WritableFill<'s, 'a, TestPlatform>,
    body: &[u8],
    lend: bool,
) -> Vec<super::device::Buffer<'a>> {
    let crc = Crc32c::detect();
    let mut lent = Vec::new();
    match next.lends(&dev.volume).filter(|_| lend) {
        Some(first) => {
            for range in cut(body.len(), first) {
                let fragment = &body[range];
                let placed = (IO_UNIT, crc.checksum(fragment));
                lent.push(lend_one(dev, buffers, next, fragment, placed));
            }
            super::volume_fixture::receive_all(next, &mut dev.volume, &dev.control, &[], 1);
        }
        None => {
            super::volume_fixture::receive_all(next, &mut dev.volume, &dev.control, body, 4096);
        }
    }
    let mut out = Vec::with_capacity(16);
    for round in 0.. {
        if next.progress(&dev.volume).outstanding_commands == 0 {
            break;
        }
        assert!(
            round < 64,
            "the next object's commands end within the rounds"
        );
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    lent
}

#[test]
fn drawn_histories_of_lent_fills_publish_no_failed_upload_and_reuse_its_places_only_behind_its_last_terminal()
 {
    let mut told = Told::default();
    for seed in 0..HISTORIES {
        lent_history(&Drawn::of(seed), &mut told);
    }
    let floors = Told {
        ahead: 512,
        failed_check: 400,
        refused_at_lend: 12,
        owed_at_end: 150,
        device_fault: 150,
        held_at_end: 250,
        referenced: 150,
        published: 200,
        same_extent: 600,
        other_places: 40,
        late_terminal: 40,
        header_ahead: 150,
        held: 40,
        kept: 150,
    };
    let kinds = [
        (told.ahead, floors.ahead),
        (HISTORIES as usize - told.ahead, floors.ahead),
        (told.failed_check, floors.failed_check),
        (told.refused_at_lend, floors.refused_at_lend),
        (told.owed_at_end, floors.owed_at_end),
        (told.device_fault, floors.device_fault),
        (told.held_at_end, floors.held_at_end),
        (told.referenced, floors.referenced),
        (told.published, floors.published),
        (told.same_extent, floors.same_extent),
        (told.other_places, floors.other_places),
        (told.late_terminal, floors.late_terminal),
        (told.header_ahead, floors.header_ahead),
        (told.held, floors.held),
        (told.kept, floors.kept),
    ];
    assert!(
        kinds.iter().all(|(ran, floor)| ran >= floor),
        "of {HISTORIES} histories too few ran one kind: {told:?}, with the floors {floors:?} for a volume that lends ahead and one that does not, and each other kind"
    );
}

#[test]
#[ignore = "a hundred and thirty thousand drawn histories take a minute or more"]
fn many_drawn_histories_of_lent_fills_publish_no_failed_upload_and_reuse_its_places_only_behind_its_last_terminal()
 {
    let mut told = Told::default();
    for seed in HISTORIES..64 * HISTORIES {
        lent_history(&Drawn::of(seed), &mut told);
    }
    println!("{told:?}");
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Parting {
    FailedCheck,
    Cancel,
    Invalidation,
    Withdrawal,
}

#[test]
fn an_upload_ended_by_a_failed_check_a_cancel_an_invalidation_or_a_withdrawal_keeps_its_places_to_its_last_terminal()
 {
    let len = 2 * BUFFER as usize + 6000;
    let crc = Crc32c::detect();
    let header = header_bytes(len as u64, CHUNK) as usize;
    let partings = [
        Parting::FailedCheck,
        Parting::Cancel,
        Parting::Invalidation,
        Parting::Withdrawal,
    ];
    let rows = (partings.into_iter())
        .flat_map(|parting| [false, true].map(|lend| (parting, lend)))
        .flat_map(|(parting, lend)| [false, true].map(|same_key| (parting, lend, same_key)))
        .flat_map(|(parting, lend, same_key)| {
            [false, true].map(|roomy| (parting, lend, same_key, roomy))
        });
    for (n, (parting, lend, same_key, roomy)) in rows.enumerate() {
        let said = format!(
            "{parting:?}, a next object of lent pieces {lend}, the same key {same_key}, room beside the extent {roomy}"
        );
        let spare = if roomy { 10 } else { 0 };
        let storage = wide_over(4, 8, 14 + spare);
        let buffers = arena_with(16, 9);
        let mut dev = Device::new(&storage, &buffers);
        dev.volume.lend_ahead(true);
        let (k, payload) = (key(1), bytes(len, 30 + n as u64));
        let next_key = if same_key { k } else { key(2) };
        let mut fill = reserve(&storage, &k, 0, len).expect("premise: the upload is reserved");
        let (slot, locator) = (fill.id().slot_index(), locator_of(&storage, &fill));
        let ballast = (storage.reserve(Some(0), Some(2 * IO_UNIT + 1), &mut budget()))
            .expect("premise: the ballast is reserved");
        assert_eq!(
            (
                locator.len_units(),
                ballast.locator().len_units(),
                partition(&storage).0.free
            ),
            (10, 3, (spare + 1) * IO_UNIT),
            "{said}: premise: the upload's ten units, three of ballast, and the clean reserve's unit beside the room"
        );
        let fresh = extent(&storage, &dev.control, locator);
        let first = fill.lends(&dev.volume).expect("premise: the fill lends");
        let pieces = cut(len, first);
        let mut lent = Vec::new();
        for (piece, range) in pieces.iter().enumerate() {
            let stated = crc.checksum(&payload[range.clone()]);
            let body = match (parting, piece) {
                (Parting::FailedCheck, 3) => altered(&payload[range.clone()]),
                _ => payload[range.clone()].to_vec(),
            };
            let placed = (IO_UNIT, stated);
            lent.push(lend_stated(&mut dev, &buffers, &mut fill, &body, placed));
        }
        let sent = commands_in(&storage, &dev.control, locator);
        let held = [
            over(&sent, header, &pieces[3]),
            over(&sent, header, &pieces[4]),
        ]
        .concat();
        assert_eq!(
            (
                sent.len(),
                held.len(),
                held.first() != held.last(),
                sent.last().map(|command| command.at)
            ),
            (3, 2, true, Some(0)),
            "{said}: premise: every command is out, one over the fourth piece, another over the fifth, and the header's behind them"
        );
        held.iter().for_each(|token| dev.control.hold(*token));
        let mut out = Vec::with_capacity(4);
        for _ in 0..4 {
            step(&mut dev.volume, &dev.control, &mut out);
            out.clear();
        }
        assert_eq!(
            (
                at_the_device(&dev.control, &sent),
                refs(&storage, slot),
                lent[3].device_held()
            ),
            (held.clone(), 1, true),
            "{said}: premise: the payload commands over the fourth and the fifth piece alone are at the device, with the fourth piece's bytes"
        );
        let true_pieces = if parting == Parting::FailedCheck {
            3
        } else {
            4
        };
        assert!(
            counted(&mut fill, &payload, &pieces[..true_pieces]),
            "{said}"
        );
        let (parted, refusal) = match parting {
            Parting::FailedCheck => {
                let wrong = crc.checksum(&altered(&payload[pieces[3].clone()]));
                assert!(
                    !fill.verified(pieces[3].start as u64, wrong),
                    "{said}: the fourth piece's bytes have another crc32c than the record's word"
                );
                (Some(ReceiveError::Refuted), FillPublishError::Incomplete)
            }
            Parting::Cancel => (None, FillPublishError::Incomplete),
            Parting::Invalidation => {
                let revoked = invalidate(&storage, &k).expect("the invalidation runs");
                assert_eq!(revoked.revoked, Some(fill.serial()), "{said}");
                (Some(ReceiveError::Revoked), FillPublishError::Incomplete)
            }
            Parting::Withdrawal => {
                let newer = crate::failover::serving::Cause::NewerFence { page: 0, fence: 9 };
                dev.volume
                    .authority_event(crate::failover::serving::Event::Withdraw(newer));
                (Some(ReceiveError::Closed), FillPublishError::Closed)
            }
        };
        assert!(!fill.is_ready(&dev.volume), "{said}");
        match parted {
            Some(parted) => {
                assert_eq!(
                    fill.receive(&mut dev.volume, &[], &mut ample_io()),
                    Err(parted),
                    "{said}: the parted upload takes no offer"
                );
                assert_eq!(
                    fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                        .err(),
                    Some(refusal),
                    "{said}: the parted upload publishes nothing"
                );
            }
            None => fill.abort(),
        }
        let mut reader = storage.register().expect("a reader registers");
        let found = lookup(&mut reader, &k, RETRIES).err();
        drop(reader);
        assert_eq!(
            found,
            Some(super::LookupError::Missing),
            "{said}: no lookup finds the parted upload"
        );
        service(&storage);
        let pass = (storage.service(&mut WorkBudget::new(1 << 12))).expect("a service pass");
        let media = extent(&storage, &dev.control, locator);
        assert_eq!(
            (
                pass.held,
                refs(&storage, slot),
                lent[3].device_held(),
                media[..IO_UNIT] == fresh[..IO_UNIT]
            ),
            (1, 1, true, false),
            "{said}: while the payload commands are at the device the extent is held, its right counted, the fourth piece with the device and the header's unit written by the command that left behind the last piece"
        );
        let ends = |at: ExtentLocator| at.start_unit() + u64::from(at.len_units());
        let body = bytes(len, 130 + n as u64);
        let version = crate::storage::CacheVersion(1);
        let mut next_lent = Vec::new();
        let early = match reserve_at(&storage, &next_key, version, 0, len) {
            Ok(next) if roomy && parting != Parting::Withdrawal => {
                let other = locator_of(&storage, &next);
                assert!(
                    other.start_unit() >= ends(locator) || locator.start_unit() >= ends(other),
                    "{said}: a reservation took units of the extent whose commands are at the device"
                );
                Some(next)
            }
            Err(FillReserveError::CleanReserve) if !roomy && parting != Parting::Withdrawal => None,
            Err(FillReserveError::Withdrawn) if parting == Parting::Withdrawal => None,
            other => panic!(
                "{said}: with the parted upload's command at the device a reservation gave {:?}",
                other.map(|_| "a fill")
            ),
        };
        service(&storage);
        dev.control.release(held[0]);
        for round in 0.. {
            assert!(
                round < 16,
                "{said}: the released command ends within the rounds"
            );
            step(&mut dev.volume, &dev.control, &mut out);
            out.clear();
            if at_the_device(&dev.control, &sent) == held[1..] {
                break;
            }
        }
        let pass = (storage.service(&mut WorkBudget::new(1 << 12))).expect("a service pass");
        assert_eq!(
            (pass.held, refs(&storage, slot)),
            (1, 1),
            "{said}: behind a terminal that is not the last the extent stays held and its right counted"
        );
        let early = early.map(|mut next| {
            next_lent = fill_next(&mut dev, &buffers, &mut next, &body, lend);
            next.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap_or_else(|refusal| {
                    panic!("{said}: the next object's publication was refused {refusal:?}")
                })
        });
        dev.control.release(held[1]);
        settle(&mut dev.volume, &dev.control);
        assert_eq!(
            (
                refs(&storage, slot),
                lent.iter().any(|buffer| buffer.device_held())
            ),
            (0, false),
            "{said}: the last terminal releases the right and returns every reference"
        );
        let pass = (storage.service(&mut WorkBudget::new(1 << 12))).expect("a service pass");
        service(&storage);
        let free = if early.is_some() { 11 } else { 11 + spare };
        assert_eq!(
            (pass.held, partition(&storage).0.free),
            (0, free * IO_UNIT),
            "{said}: behind the last terminal the service pass returns the parted upload's units"
        );
        if parting == Parting::Withdrawal {
            assert_eq!(
                reserve_at(&storage, &next_key, version, 0, len).err(),
                Some(FillReserveError::Withdrawn),
                "{said}: the withdrawn tenure's volume places no successor in the returned units"
            );
            drop((lent, ballast));
            service(&storage);
            continue;
        }
        let lease = early.unwrap_or_else(|| {
            let mut next = reserve_at(&storage, &next_key, version, 0, len)
                .expect("behind the last terminal the next object is reserved");
            assert_eq!(
                locator_of(&storage, &next),
                locator,
                "{said}: the next object takes the parted upload's extent"
            );
            next_lent = fill_next(&mut dev, &buffers, &mut next, &body, lend);
            next.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap_or_else(|refusal| {
                    panic!("{said}: the next object's publication was refused {refusal:?}")
                })
        });
        settle(&mut dev.volume, &dev.control);
        assert_eq!(dev.control.outstanding(), 0, "{said}");
        assert!(
            dev.read(&lease) == body,
            "{said}: the next object reads its own bytes behind the parted upload's terminal"
        );
        drop(lease);
        assert!(
            stored(&storage, &mut dev, &next_key).as_deref() == Some(&body[..])
                && (same_key || stored(&storage, &mut dev, &k).is_none()),
            "{said}: a lookup finds the next object's bytes under its key and nothing of the parted upload"
        );
        drop((lent, next_lent, ballast));
        retire_all(&storage, &[k, next_key]);
    }
}

#[test]
fn a_byte_written_into_a_lent_packet_s_pad_while_its_command_is_out_is_the_byte_the_drive_stores() {
    let len = BUFFER as usize + 6000;
    let header = header_bytes(len as u64, CHUNK) as usize;
    let at = 7;
    for late in [false, true] {
        let storage = wide(2, 8);
        let buffers = arena_with(8, 4);
        let mut dev = Device::new(&storage, &buffers);
        dev.volume.lend_ahead(true);
        let payload = bytes(len, 77);
        let k = key(1);
        let mut fill = reserve(&storage, &k, 0, len).unwrap();
        let fragments = cut(len, fill.lends(&dev.volume).unwrap());
        let mut packets = Vec::new();
        for (n, range) in fragments.into_iter().enumerate() {
            let front = if n == 0 { header } else { 0 };
            let laid = (front, AROUND, true);
            packets.push(lend_framed(
                &mut dev,
                &buffers,
                &mut fill,
                &payload[range],
                laid,
            ));
        }
        let tokens = write_tokens(&dev.control);
        let sent = 1;
        assert_eq!(
            (header, tokens.len(), packets[0].device_held()),
            (124, 2, true),
            "premise: the last piece's lend sends the second segment's command and the first segment's behind it, and the drive holds the first packet, whose pad carries the header"
        );
        dev.control.hold(tokens[sent]);
        let mut out = Vec::with_capacity(4);
        step(&mut dev.volume, &dev.control, &mut out);
        assert!(
            out.is_empty() && !fill.is_ready(&dev.volume),
            "premise: the first segment's command is out"
        );
        let pad = IO_UNIT + at;
        let sealed = packets[0].bytes()[pad];
        if late {
            let memory = packets[0].range(BUFFER).unwrap();
            // The late case overwrites `pad` while `tokens[sent]` is outstanding. `submit_write_list` requires submitted bytes to stay unchanged until the caller picks the completion or quiesce returns `Stopped`.
            unsafe { memory.addr().as_ptr().add(pad).write(!sealed) };
        }
        dev.control.release(tokens[sent]);
        settle(&mut dev.volume, &dev.control);
        let session = dev.volume.session();
        let built = record_bytes(&storage, k, fill.id(), session, &[], &payload);
        let stored = extent(&storage, &dev.control, locator_of(&storage, &fill));
        let differing: Vec<usize> = (0..built.len())
            .filter(|&byte| stored[byte] != built[byte])
            .collect();
        assert_eq!(
            differing,
            if late { vec![at] } else { Vec::new() },
            "late write {late}: the drive stores the byte the pad holds when the command executes, and every other byte of the encoder's record"
        );
        if late {
            fill.abort();
            settle(&mut dev.volume, &dev.control);
            drop(packets);
            retire_all(&storage, &[]);
        } else {
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap();
            assert!(dev.read(&lease) == payload);
            drop((lease, packets));
            retire_all(&storage, &[k]);
        }
    }
}

#[test]
fn a_fill_that_a_busy_shard_gate_hands_back_bound_takes_no_receive_and_publishes_its_own_bytes() {
    use super::publication::Kept;
    let two_commands = BUFFER as usize + 6000;
    for (len, settled) in [
        (two_commands, true),
        (two_commands, false),
        (1_000, true),
        (1_000, false),
    ] {
        let storage = wide(3, 8);
        let buffers = arena_with(8, 4);
        let mut dev = Device::new(&storage, &buffers);
        let (payload, other) = (bytes(len, 5), bytes(len, 77));
        let mut fill = reserve(&storage, &key(1), 0, len).unwrap();
        super::volume_fixture::receive_all(
            &mut fill,
            &mut dev.volume,
            &dev.control,
            &payload,
            4096,
        );
        settle(&mut dev.volume, &dev.control);
        let locator = locator_of(&storage, &fill);
        let session = dev.volume.session();
        let built = record_bytes(&storage, key(1), fill.id(), session, &[], &payload);
        assert!(
            extent(&storage, &dev.control, locator) == built,
            "{len}: premise: the record is on the drive"
        );
        let gate = super::owner_fixture::hold_shard(&storage);
        let mut kept = Kept::Nothing;
        let busy = fill.publish_keeping(
            &mut dev.volume,
            (u64::MAX, None),
            TRIES,
            &mut budget(),
            &mut kept,
        );
        drop(gate);
        assert!(
            busy.is_err() && kept == Kept::Fill && fill.is_bound(),
            "{len}: premise: the busy gate hands the fill back bound"
        );
        let mut second = reserve(&storage, &key(2), 0, len).unwrap();
        super::volume_fixture::receive_all(
            &mut second,
            &mut dev.volume,
            &dev.control,
            &other,
            4096,
        );
        settle(&mut dev.volume, &dev.control);
        let writes = super::volume_fixture::writes(&dev.control);
        let answer = fill.receive(&mut dev.volume, &[], &mut ample_io());
        if settled {
            settle(&mut dev.volume, &dev.control);
        }
        let mut kept = Kept::Nothing;
        let published = fill.publish_keeping(
            &mut dev.volume,
            (u64::MAX, None),
            TRIES,
            &mut budget(),
            &mut kept,
        );
        settle(&mut dev.volume, &dev.control);
        let sent = super::volume_fixture::writes(&dev.control) - writes;
        let stands = extent(&storage, &dev.control, locator) == built;
        let read = published.as_ref().ok().map(|lease| {
            let hit = super::volume_fixture::read_back(&mut dev.volume, &dev.control, lease);
            if hit.bytes == payload {
                "its own bytes"
            } else if !hit.bytes.is_empty() && other.starts_with(&hit.bytes) {
                "the other upload's bytes"
            } else {
                "neither upload's bytes"
            }
        });
        assert_eq!(
            (answer, sent, stands, read),
            (Err(ReceiveError::Closed), 0, true, Some("its own bytes")),
            "{len} bytes, the second try behind the device's turn: {settled}"
        );
        drop(published);
        second.abort();
    }
}

#[test]
fn a_fill_that_a_refused_publication_ended_takes_no_lend_and_sends_no_command() {
    use super::publication::Kept;
    let (storage, buffers) = sixteen_chunk_storage();
    let (mut dev, mut fill, _payload, packets, mut pieces) =
        sixteen_begun(&storage, &buffers, 36, SIXTEEN.0);
    let mut kept = Kept::Nothing;
    let refused = fill.publish_keeping(
        &mut dev.volume,
        (u64::MAX, None),
        TRIES,
        &mut budget(),
        &mut kept,
    );
    assert!(
        refused.err() == Some(FillPublishError::Incomplete) && kept == Kept::Nothing,
        "premise: a fill with one piece of thirty-two refuses its publication and ends"
    );
    let writes = super::volume_fixture::writes(&dev.control);
    let offered = fill.lend_offer(&mut dev.volume, &mut pieces, &mut ample_io());
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        (
            offered.map_err(|(taken, _, refusal)| (taken, refusal)),
            super::volume_fixture::writes(&dev.control) - writes
        ),
        (Err((0, ReceiveError::Closed)), 0),
        "the ended fill's extent takes no command"
    );
    drop(packets);
}

#[test]
fn a_fill_that_a_refused_publication_ended_counts_no_piece() {
    use super::publication::Kept;
    let (storage, buffers) = sixteen_chunk_storage();
    let (mut dev, mut fill, payload, packets, _pieces) =
        sixteen_begun(&storage, &buffers, 36, SIXTEEN.0);
    let first = fill.lends(&dev.volume).unwrap();
    let mut kept = Kept::Nothing;
    let refused = fill.publish_keeping(
        &mut dev.volume,
        (u64::MAX, None),
        TRIES,
        &mut budget(),
        &mut kept,
    );
    assert!(
        refused.err() == Some(FillPublishError::Incomplete) && kept == Kept::Nothing,
        "premise: a fill with one piece owed refuses its publication and ends"
    );
    let checksum = Crc32c::detect().checksum(&payload[..first]);
    assert!(
        !fill.verified(0, checksum),
        "the ended fill counts no piece"
    );
    drop(packets);
}

/// Three records of one page each, laid side by side on the drive, leave in one command, and each page holds the
/// encoder's record. Of the six write buffers, whose bytes the case painted ahead, one alone holds a record's key: the
/// run's. The form that stages each record in its own buffer and copies it into the run leaves the keys of the two
/// later records in two more.
#[test]
fn a_record_of_one_page_is_laid_in_the_run_that_it_follows_and_in_no_buffer_of_its_own() {
    const PAINT: u8 = 0xEE;
    let (storage, buffers) = joining(JOIN, 4096);
    let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
    let write = super::device::PoolKind::ReceiveWrite;
    let all = || (0..6).map(|_| buffers.acquire(write).expect("a free write buffer"));
    all()
        .collect::<Vec<_>>()
        .iter_mut()
        .for_each(|buffer| buffer.bytes_mut().fill(PAINT));
    let records = [(1, 1_000), (2, 1), (3, 3_900)].map(|(n, len)| (key(n), bytes(len, n.into())));
    dev.control.clear_capture();
    let mut fills: Vec<_> = (records.iter())
        .map(|(k, payload)| reserve(&storage, k, 0, payload.len()).unwrap())
        .collect();
    for (fill, (_, payload)) in fills.iter_mut().zip(&records) {
        let mut work = ample_io();
        let taken = fill.receive(&mut dev.volume, payload, &mut work);
        assert_eq!((taken, fill.submit_refused()), (Ok(payload.len()), false));
        assert_eq!((work.operations_used(), work.bytes_used()), (1, IO_UNIT));
    }
    dev.volume.flush_writes();
    let first = locator_of(&storage, &fills[0]);
    let start = super::volume_fixture::device_byte(&storage, first) as u64;
    assert_eq!(write_ranges(&dev.control), [(start, 3 * IO_UNIT as u32)]);
    settle(&mut dev.volume, &dev.control);
    for (fill, (k, payload)) in fills.iter().zip(&records) {
        assert_eq!(first_difference(&storage, &dev, fill, *k, payload), None);
    }
    let free: Vec<_> = all().collect();
    let holding = |(k, _): &(Key, Vec<u8>)| {
        let holds = |buffer: &&super::device::Buffer<'_>| {
            buffer.bytes().windows(k.len()).any(|bytes| bytes == k)
        };
        free.iter().filter(holds).count()
    };
    assert_eq!(records.each_ref().map(holding), [1, 1, 1]);
    let marked = free
        .iter()
        .filter(|buffer| buffer.bytes()[..64] != [PAINT; 64]);
    assert_eq!(marked.count(), 1, "write buffers that took a record");
    drop(free);
    for (fill, (_, payload)) in fills.into_iter().zip(&records) {
        let lease = (fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())).unwrap();
        assert!(dev.read(&lease) == *payload);
    }
    retire_all(&storage, &records.map(|(k, _)| k));
}

/// The second record follows the first one's run while its call may send no command, so it stays in its own buffer.
/// The run then leaves with one page. The retry sends the second record whole, behind it.
#[test]
fn a_record_that_may_not_join_leaves_no_page_in_the_run_and_goes_whole_on_its_retry() {
    let (storage, buffers) = joining(JOIN, 4096);
    let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
    let records = [(1, 1_000), (2, 2_000)].map(|(n, len)| (key(n), bytes(len, n.into())));
    dev.control.clear_capture();
    let [mut ahead, mut behind] =
        (records.each_ref()).map(|(k, payload)| reserve(&storage, k, 0, payload.len()).unwrap());
    let taken = ahead.receive(&mut dev.volume, &records[0].1, &mut ample_io());
    assert_eq!(taken, Ok(1_000));
    let taken = behind.receive(&mut dev.volume, &records[1].1, &mut WorkBudget::new(8));
    assert_eq!((taken, behind.submit_refused()), (Ok(2_000), true));
    dev.volume.flush_writes();
    let place = |fill: &WritableFill<'_, '_, TestPlatform>| {
        super::volume_fixture::device_byte(&storage, locator_of(&storage, fill)) as u64
    };
    let page = IO_UNIT as u32;
    assert_eq!(write_ranges(&dev.control), [(place(&ahead), page)]);
    settle(&mut dev.volume, &dev.control);
    assert_eq!(behind.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
    dev.volume.flush_writes();
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        write_ranges(&dev.control),
        [(place(&ahead), page), (place(&behind), page)]
    );
    for (fill, (k, payload)) in [ahead, behind].into_iter().zip(&records) {
        assert_eq!(first_difference(&storage, &dev, &fill, *k, payload), None);
        drop((fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())).unwrap());
    }
    retire_all(&storage, &records.map(|(k, _)| k));
}

/// No write buffer of six is free, and each receive of the first page is refused for want of one and leaves no write
/// set behind. The first receive with a buffer free takes that one for the run, and the two pages behind it join with
/// none free.
#[test]
fn a_page_that_joins_asks_for_no_write_buffer_and_one_refused_for_want_of_a_buffer_leaves_no_write_set()
 {
    let (storage, buffers) = joining(JOIN, 4096);
    let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
    let write = super::device::PoolKind::ReceiveWrite;
    let mut kept: Vec<_> = (0..6).map(|_| buffers.acquire(write).unwrap()).collect();
    let payload = bytes(1_000, 80);
    let mut fills = [1, 2, 3].map(|n| reserve(&storage, &key(n), 0, 1_000).unwrap());
    dev.control.clear_capture();
    for _ in 0..1_000 {
        let taken = fills[0].receive(&mut dev.volume, &payload, &mut ample_io());
        assert_eq!(taken, Err(ReceiveError::PoolExhausted));
    }
    drop(kept.pop());
    for fill in &mut fills {
        let taken = fill.receive(&mut dev.volume, &payload, &mut ample_io());
        assert_eq!(taken, Ok(1_000));
    }
    assert!(
        buffers.acquire(write).is_err(),
        "premise: the run holds the one buffer"
    );
    dev.volume.flush_writes();
    let first = super::volume_fixture::device_byte(&storage, locator_of(&storage, &fills[0]));
    assert_eq!(
        write_ranges(&dev.control),
        [(first as u64, 3 * IO_UNIT as u32)]
    );
    settle(&mut dev.volume, &dev.control);
    for fill in fills {
        let lease = (fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())).unwrap();
        assert!(dev.read(&lease) == payload);
    }
    retire_all(&storage, &[1, 2, 3].map(key));
}

/// The bytes of the second of three records changed behind their check. Its receive is refused and no command of the
/// run holds its page: the records beside it leave in a command each, and its place on the drive keeps its old bytes.
#[test]
fn a_record_whose_bytes_changed_behind_their_check_joins_no_run() {
    let (storage, buffers) = joining(JOIN, 4096);
    let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
    let records = [1, 2, 3].map(|n| (key(n), bytes(1_000, n.into())));
    dev.control.clear_capture();
    let mut fills =
        (records.each_ref()).map(|(k, payload)| reserve(&storage, k, 0, payload.len()).unwrap());
    let locators = fills.each_ref().map(|fill| locator_of(&storage, fill));
    let old = extent(&storage, &dev.control, locators[1]);
    for (n, (fill, (_, payload))) in fills.iter_mut().zip(&records).enumerate() {
        let mut input = payload.clone();
        input[999] ^= u8::from(n == 1);
        let part = whole(payload);
        let taken = fill.receive_verified(&mut dev.volume, &input, part, &mut ample_io());
        let expected = [Ok(1_000), Err(ReceiveError::Refuted), Ok(1_000)][n];
        assert_eq!(taken, expected, "record {n}");
    }
    dev.volume.flush_writes();
    let place = |n: usize| super::volume_fixture::device_byte(&storage, locators[n]) as u64;
    let page = IO_UNIT as u32;
    assert_eq!(
        write_ranges(&dev.control),
        [(place(0), page), (place(2), page)]
    );
    settle(&mut dev.volume, &dev.control);
    assert!(extent(&storage, &dev.control, locators[1]) == old);
    let [first, second, third] = fills;
    assert_eq!(
        (second.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())).err(),
        Some(FillPublishError::Incomplete)
    );
    for (fill, n) in [(first, 0), (third, 2)] {
        let (k, payload) = &records[n];
        assert_eq!(first_difference(&storage, &dev, &fill, *k, payload), None);
        drop((fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())).unwrap());
    }
    retire_all(&storage, &[records[0].0, records[2].0]);
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let ledger = access.tables().state.ledger;
    access.release();
    assert_eq!(
        ledger.free,
        live.records().len(),
        "every slot returned: {ledger:?}"
    );
}

#[path = "writable_parts_tests.rs"]
mod parts;
