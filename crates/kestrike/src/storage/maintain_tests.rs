//! Budgeted maintenance through the public surface: recovery of usable
//! capacity after `CleanReserve`, the in-flight bound while grace is blocked,
//! the minimum and zero budgets, the single holder, poisoning, stage
//! fairness, closed-storage delegation, watermark validation, the in-flight
//! unit count, and honest reports.

use std::cell::Cell;

use super::budget::{BudgetDimension, WorkBudget};
use super::closing::ClosingReport;
use super::config::StorageConfig;
use super::evict::Commit;
use super::geometry::EXTENT_PAYLOAD;
use super::lookup_tests::{key, lookup};
use super::maintain::{
    DomainReport, INTERPOSE_BEFORE_HEADROOM_SELECT, INTERPOSE_BEFORE_STAGE, MaintainError,
    MaintainReport, MaintainStage,
};
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::publish_tests::{PAGE, RETRIES, index_config, storage_config};
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;
use super::volume::{VolumeConfig, VolumeWatermarks};
use super::{ConfigError, Finalization, MaintainDue, Maintained};
use crate::index::{IndexConfig, ShardIndex};

const SLOTS: usize = 40;
/// Units of the volume: every published object below spans one, so fifteen
/// objects fill it beside the reserve while slots remain free.
const UNITS: usize = 16;
/// The fixture volume's one-unit clean reserve, in bytes: a full volume
/// keeps this many free.
const RESERVE: usize = crate::storage::IO_UNIT;

pub(super) fn watermarks(low_units: u64, min_free_slots: usize) -> VolumeWatermarks {
    VolumeWatermarks {
        low_units,
        min_free_slots,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    }
}

/// An indexed storage of `units` units and `SLOTS` slots with the given
/// maintenance watermarks.
pub(super) fn storage_with(marks: Option<VolumeWatermarks>) -> Storage<TestPlatform> {
    storage_on(UNITS, marks)
}

fn storage_on(units: usize, marks: Option<VolumeWatermarks>) -> Storage<TestPlatform> {
    storage_capped(units, marks, storage_config(SLOTS).body_cap)
}

/// As [`storage_on`], admitting bodies of up to `body_cap` bytes.
pub(super) fn storage_capped(
    units: usize,
    marks: Option<VolumeWatermarks>,
    body_cap: usize,
) -> Storage<TestPlatform> {
    storage_sharded(units, marks, body_cap, 1)
}

fn storage_sharded(
    units: usize,
    marks: Option<VolumeWatermarks>,
    body_cap: usize,
    shards: usize,
) -> Storage<TestPlatform> {
    storage_arena(units, marks, body_cap, shards, 0, SLOTS)
}

/// As [`storage_sharded`], with `block_roots` sequence arena roots and a
/// search allowance that funds the largest extent, so the storage promises
/// objects of several extents.
pub(super) fn storage_arena(
    units: usize,
    marks: Option<VolumeWatermarks>,
    body_cap: usize,
    shards: usize,
    block_roots: usize,
    slots: usize,
) -> Storage<TestPlatform> {
    let mut volume = crate::storage::test_volume(units * crate::storage::IO_UNIT, slots);
    volume.maintenance = marks;
    volume.block_roots = block_roots;
    if block_roots > 0 {
        volume.alloc_search_words = crate::storage::work_bound(units as u64, slots, 64);
    }
    storage_over(volume, body_cap, shards, slots)
}

fn storage_over(
    volume: VolumeConfig,
    body_cap: usize,
    shards: usize,
    slots: usize,
) -> Storage<TestPlatform> {
    let limits = vec![crate::index::shard_room(slots, shards); shards];
    let fills = vec![2usize; shards];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let config = StorageConfig {
        lease_limit: 64,
        body_cap,
        volume,
        ..storage_config(slots)
    };
    let validated = config.validate().unwrap();
    let index = index.validate(&validated).unwrap();
    let placement = PlacementConfig { control_home: 0 };
    let storage =
        Storage::initialize_indexed(&validated, index, &placement, TestPlatform::heap(PAGE))
            .unwrap();
    storage.platform.ticks(&[Some(1)]);
    storage
}

/// A storage whose headroom keeps `low_units` free units and one free slot.
pub(super) fn ready(low_units: u64) -> Storage<TestPlatform> {
    storage_with(Some(watermarks(low_units, 1)))
}

pub(super) fn generous() -> WorkBudget {
    WorkBudget::new(1 << 16)
}

fn open(result: Result<Maintained, MaintainError>) -> MaintainReport {
    match result {
        Ok(Maintained::Open(report)) => report,
        other => panic!("expected an open report, got {other:?}"),
    }
}

pub(super) fn maintain(storage: &Storage<TestPlatform>) -> MaintainReport {
    open(storage.maintain(&mut generous()))
}

/// A one-unit object for key `n`.
fn publish_big(storage: &Storage<TestPlatform>, n: u8) -> usize {
    super::lookup_tests::publish(storage, key(n), u64::MAX, &[n; 100]).slot_index()
}

fn reserve_big(storage: &Storage<TestPlatform>) -> Result<(), ReserveError> {
    storage
        .reserve(Some(4), Some(100), &mut generous())
        .map(drop)
}

/// Returns every evicted extent, then publishes fresh keys from `next` until
/// the volume is full again.
fn refill(storage: &Storage<TestPlatform>, next: &mut u8) {
    let _ = storage.certify(&mut generous()).unwrap();
    storage.service(&mut generous()).unwrap();
    while storage.pool_report().unwrap().ledger.unwrap().raw.free != RESERVE {
        publish_big(storage, *next);
        *next += 1;
    }
}

/// Fills the volume with published objects and returns their keys.
pub(super) fn fill_big(storage: &Storage<TestPlatform>) -> Vec<u8> {
    let mut keys = Vec::new();
    while storage.pool_report().unwrap().ledger.unwrap().raw.free != RESERVE {
        let n = keys.len() as u8 + 1;
        publish_big(storage, n);
        keys.push(n);
    }
    keys
}

/// A volume full of unleased residents refuses `CleanReserve`; funded calls,
/// which run grace and service themselves, make the next same-size
/// reservation succeed. The same witness with every resident leased, the
/// reject-everything control, never recovers and reports blocked.
#[test]
fn funded_maintenance_recovers_a_full_volume() {
    let storage = ready(2);
    fill_big(&storage);
    assert_eq!(reserve_big(&storage), Err(ReserveError::CleanReserve));
    let mut calls = 0;
    while reserve_big(&storage).is_err() {
        maintain(&storage);
        calls += 1;
        assert!(calls < 100, "maintenance never recovered the volume");
    }
    assert!(storage.maintain_totals().evicted >= 1);

    let control = ready(2);
    let keys = fill_big(&control);
    let mut reader = control.register().unwrap();
    let leases: Vec<_> = keys
        .iter()
        .map(|&n| lookup(&mut reader, &key(n), RETRIES).unwrap())
        .collect();
    let mut blocked = false;
    for _ in 0..100 {
        blocked |= maintain(&control).blocked_by_readers_or_io;
    }
    assert!(reserve_big(&control).is_err(), "the control recovered");
    assert!(blocked);
    assert_eq!(control.maintain_totals().evicted, 0);
    drop(leases);
}

#[test]
fn a_least_call_over_shared_pages_does_the_work_of_a_call_over_none_when_no_slot_has_a_page() {
    let calls = |shares: bool, multiple: usize, keys: u64| {
        let mut volume = crate::storage::test_volume(UNITS * crate::storage::IO_UNIT, SLOTS);
        volume.maintenance = Some(watermarks(8, 1));
        volume.shared_tails = shares;
        let mut storage = storage_over(volume, storage_config(SLOTS).body_cap, 1, SLOTS);
        storage.install_hasher(crate::index::KeyHasher::with_key_pair(keys, !keys));
        let mut next = fill_big(&storage).len() as u8;
        let funded = storage.maintain_steps(multiple);
        let calls: Vec<_> = (0..120)
            .map(|call| {
                let mut budget = WorkBudget::new(funded);
                let report = open(storage.maintain(&mut budget));
                let free = storage.pool_report().unwrap().ledger.unwrap().raw.free;
                if call % 4 == 0 && free > RESERVE {
                    next += 1;
                    publish_big(&storage, next);
                }
                let steps = funded - budget.remaining();
                ((report.evicted, report.reclaimed_bytes), steps)
            })
            .collect();
        let (work, steps): (Vec<_>, Vec<_>) = calls.into_iter().unzip();
        (funded, work, steps.into_iter().max())
    };
    for (multiple, keys) in [1, 4]
        .into_iter()
        .flat_map(|of| (0..8).map(move |keys| (of, keys)))
    {
        let (least, off, _) = calls(false, multiple, keys);
        let (over, on, most) = calls(true, multiple, keys);
        assert!(least < over, "premise: the least holds a page's return");
        let evicted: usize = off.iter().map(|call| call.0).sum();
        assert!(evicted > 16, "premise: the calls evict: {evicted}");
        assert_eq!(on, off, "keys {keys}");
        assert!(
            most <= Some(least),
            "{most:?} steps in one call over {least}"
        );
    }
}

/// Retired extents held by leases do not come back, so maintenance keeps
/// evicting unleased residents until a reservation succeeds.
#[test]
fn held_retired_capacity_is_recovered_from_unleased_residents() {
    let storage = ready(2);
    let keys = fill_big(&storage);
    let mut reader = storage.register().unwrap();
    let held: Vec<_> = keys[..4]
        .iter()
        .map(|&n| {
            let lease = lookup(&mut reader, &key(n), RETRIES).unwrap();
            let ended = super::attempt_tests::invalidate(&storage, &key(n)).unwrap();
            (lease, ended.removed.unwrap().0)
        })
        .collect();
    let mut calls = 0;
    while reserve_big(&storage).is_err() {
        maintain(&storage);
        calls += 1;
        assert!(calls < 100);
    }
    for (_, id) in &held {
        assert_eq!(
            storage.slot_state(id.slot()).unwrap().0,
            super::tables::SlotState::Retired,
            "a held extent never returns while its lease is out"
        );
    }
    assert!(storage.domain_report().unwrap().detached >= 4);
    drop(held);
}

/// Grace blocked by a pinned reader and no leases: calls stop evicting once
/// `placeable_units + in_flight_units`, which at this fixture's one-unit
/// charge equals `free_units + in_flight_units`, reaches `low_units`, not
/// before and not at it, in flight stays within the watermarks' bound, and
/// with no claimable unit the report says blocked.
#[test]
fn a_blocked_grace_bounds_eviction_by_the_targets() {
    let target = 3;
    let storage = ready(target);
    fill_big(&storage);
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    let mut last = MaintainReport::default();
    for _ in 0..60 {
        last = maintain(&storage);
        let domain = storage.domain_report().unwrap();
        // The unit watermark, the slot watermark and one call's victim.
        assert!(domain.in_flight as u64 <= target + 1 + 1, "{domain:?}");
    }
    let domain = storage.domain_report().unwrap();
    // The full volume keeps its one-unit reserve free, which counts toward
    // the target beside the units in flight.
    assert_eq!((domain.free_units, domain.claimable_units), (1, 0));
    assert_eq!(domain.in_flight_units, target - 1);
    assert_eq!(domain.in_flight as u64, target - 1);
    // In-flight and detached capacity is never reservable.
    assert!(matches!(
        reserve_big(&storage),
        Err(ReserveError::CleanReserve)
    ));
    let before = storage.maintain_totals().evicted;
    for _ in 0..10 {
        last = maintain(&storage);
    }
    assert_eq!(
        storage.maintain_totals().evicted,
        before,
        "eviction stopped at target"
    );
    if last.domain.is_some() {
        assert!(last.blocked_by_readers_or_io);
    }
    let mut saw_blocked = false;
    for _ in 0..10 {
        let report = maintain(&storage);
        saw_blocked |= report.blocked_by_readers_or_io && report.domain.is_some();
    }
    assert!(saw_blocked);
    drop(protected);
}

/// Budgets 0, 1 and one short of the minimum refuse before the root gate
/// with nothing debited and no cursor moved; the minimum runs the stage the
/// cursor stands in, from every starting stage, and the cursor moves past
/// what ran; a large budget runs every stage once.
#[test]
fn the_minimum_runs_one_stage_and_less_runs_none() {
    let storage = ready(2);
    fill_big(&storage);
    let minimum = storage.maintain_minimum();
    for allowance in [0, 1, minimum - 1] {
        let mut spent = WorkBudget::new(allowance);
        assert_eq!(
            storage.maintain(&mut spent),
            Err(MaintainError::BudgetExhausted)
        );
        assert_eq!(spent.counters(), WorkBudget::new(0).counters());
    }
    let mut stage = MaintainStage::Fills;
    for _ in 0..5 {
        let report = open(storage.maintain(&mut WorkBudget::new(minimum)));
        assert_eq!(report.started_in, stage);
        let ran = stages_ran(&report);
        // The starting stage decided; the call stops in front of the first
        // stage it cannot fund, where the next call starts, or after one
        // pass over all five, which leaves the cursor where it started.
        assert!(ran[stage as usize], "{report:?}");
        assert!(
            report.budget_exhausted && report.more_work || ran.iter().all(|&ran| ran),
            "{report:?}"
        );
        let mut next = stage as usize;
        while ran[next % 5] && next < stage as usize + 5 {
            next += 1;
        }
        stage = MaintainStage::ALL[next % 5];
    }
    // Every stage as the starting one decides at the minimum, from a full
    // volume with nothing in flight, so headroom has a victim to give.
    let mut next_key = 100;
    for start in MaintainStage::ALL {
        refill(&storage, &mut next_key);
        storage
            .maintain
            .stage
            .store(start as usize, std::sync::atomic::Ordering::Relaxed);
        let report = open(storage.maintain(&mut WorkBudget::new(minimum)));
        assert_eq!(report.started_in, start);
        let stages = [
            report.fills,
            report.certify,
            report.reclaim,
            report.expiry,
            report.headroom,
        ];
        // The starting stage made at least one decision: a stage minimum
        // short of what one decision needs would stop it before any.
        let stage = stages[start as usize];
        assert!(stage.ran, "{start:?}: {report:?}");
        match start {
            MaintainStage::Fills | MaintainStage::Reclaim | MaintainStage::Expiry => {
                assert!(stage.visited > 0 || stage.done, "{start:?}: {report:?}");
            }
            MaintainStage::Certify => {}
            MaintainStage::Headroom => {
                assert_eq!(
                    report.evicted, 1,
                    "the full volume gave a victim: {report:?}"
                );
            }
        }
    }
    let report = open(storage.maintain(&mut WorkBudget::new(usize::MAX)));
    assert!(report.fills.ran && report.headroom.ran && !report.budget_exhausted);
    let report = maintain(&storage);
    assert!(
        report.fills.ran
            && report.reclaim.ran
            && report.certify.ran
            && report.expiry.ran
            && report.headroom.ran
    );
}

/// A second caller finds the root gate held: `Contended`, one attempt
/// charged, nothing else.
#[test]
fn a_second_caller_is_contended_for_one_attempt() {
    let storage = ready(2);
    let guard = storage.maintain.gate.try_lock().unwrap();
    let mut spent = generous();
    let stage = storage
        .maintain
        .stage
        .load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(storage.maintain(&mut spent), Err(MaintainError::Contended));
    assert_eq!(
        storage
            .maintain
            .stage
            .load(std::sync::atomic::Ordering::Relaxed),
        stage
    );
    assert_eq!(spent.counters().coordination_attempts, 1);
    assert_eq!(spent.remaining(), (1 << 16) - 1);
    drop(guard);
    maintain(&storage);
}

thread_local! {
    static AT: Cell<Option<MaintainStage>> = const { Cell::new(None) };
    static STORAGE: Cell<Option<&'static Storage<TestPlatform>>> = const { Cell::new(None) };
}

/// Bounds outside the storage module use this count because `MaintainStage::ALL` is private.
pub(crate) const MAINTAIN_STAGES: usize = MaintainStage::ALL.len();

/// The next maintenance call starts at `MaintainStage::Headroom`.
pub(crate) fn start_at_headroom(storage: &Storage<TestPlatform>) {
    let stage = MaintainStage::Headroom as usize;
    (storage.maintain.stage).store(stage, std::sync::atomic::Ordering::Relaxed);
}

/// While `f` runs, maintenance calls on this thread reset `storage`'s saved stage cursor to `MaintainStage::Expiry` before `MaintainStage::Reclaim`.
/// The hook and the storage reference clear when `f` returns or unwinds.
pub(crate) fn with_restarting_stage_cursor<T>(
    storage: &'static Storage<TestPlatform>,
    f: impl FnOnce() -> T,
) -> T {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            INTERPOSE_BEFORE_STAGE.with(|hook| hook.set(None));
            STORAGE.with(|cell| cell.set(None));
        }
    }
    assert!(
        INTERPOSE_BEFORE_STAGE.with(Cell::get).is_none(),
        "no other stage hook is installed on this thread"
    );
    STORAGE.with(|cell| cell.set(Some(storage)));
    INTERPOSE_BEFORE_STAGE.with(|hook| {
        hook.set(Some(|stage| {
            if stage == MaintainStage::Reclaim
                && let Some(storage) = STORAGE.with(Cell::get)
            {
                storage.maintain.stage.store(
                    MaintainStage::Expiry as usize,
                    std::sync::atomic::Ordering::Relaxed,
                );
            }
        }))
    });
    let _clear = Clear;
    f()
}

/// A panic inside a call poisons the root gate: later calls refuse
/// `Poisoned`, while reservation, close and the close service's drain keep
/// working through to a drained finalization.
#[test]
fn a_panic_inside_maintenance_poisons_only_maintenance() {
    let mut storage = ready(2);
    publish_big(&storage, 1);
    INTERPOSE_BEFORE_STAGE.with(|hook| {
        hook.set(Some(|stage| {
            if stage == MaintainStage::Certify {
                panic!("a stage panicked");
            }
        }))
    });
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        storage.maintain(&mut generous())
    }));
    INTERPOSE_BEFORE_STAGE.with(|hook| hook.set(None));
    assert!(unwound.is_err());
    assert_eq!(
        storage.maintain(&mut generous()),
        Err(MaintainError::Poisoned)
    );
    assert!(reserve_big(&storage).is_ok());
    storage.close();
    drain_closed(&storage);
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (domain.members, domain.detached, domain.in_flight),
        (0, 0, 0)
    );
    assert_eq!(
        super::test_platform::finalize(&mut storage),
        Ok(Finalization::Drained)
    );
}

/// A panic inside a call poisons the root gate (module doc, "A panic under
/// the root gate poisons it: later calls refuse `Poisoned`"), on a thread
/// that is not unwinding and from a destructor that catches the panic while
/// its thread unwinds from another: the guard, taken during the unwind,
/// would release open on drop.
#[test]
fn a_panic_inside_maintenance_poisons_the_root_gate_even_during_unwinding() {
    struct MaintainsOnDrop<'a> {
        storage: &'a Storage<TestPlatform>,
        panicked: &'a Cell<bool>,
    }
    impl Drop for MaintainsOnDrop<'_> {
        fn drop(&mut self) {
            let storage = self.storage;
            let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                storage.maintain(&mut generous()).map(|_| ())
            }));
            self.panicked.set(unwound.is_err());
        }
    }
    for unwinding in [false, true] {
        let storage = ready(2);
        publish_big(&storage, 1);
        INTERPOSE_BEFORE_STAGE.with(|hook| {
            hook.set(Some(|stage| {
                if stage == MaintainStage::Certify {
                    panic!("a stage panicked");
                }
            }))
        });
        let panicked = Cell::new(false);
        if unwinding {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _maintainer = MaintainsOnDrop {
                    storage: &storage,
                    panicked: &panicked,
                };
                panic!("an unrelated panic with a live maintainer");
            }));
            assert!(outcome.is_err());
        } else {
            drop(MaintainsOnDrop {
                storage: &storage,
                panicked: &panicked,
            });
        }
        INTERPOSE_BEFORE_STAGE.with(|hook| hook.set(None));
        assert!(
            panicked.get(),
            "premise: the call panicked, unwinding={unwinding}"
        );
        assert_eq!(
            storage.maintain(&mut generous()),
            Err(MaintainError::Poisoned),
            "unwinding={unwinding}"
        );
    }
}

/// Runs close service through maintenance until a call completes a pass.
fn drain_closed(storage: &Storage<TestPlatform>) -> ClosingReport {
    for _ in 0..20 {
        match storage.maintain(&mut generous()) {
            Ok(Maintained::Closed(report))
                if report.complete && report.blockers.held_slots == 0 =>
            {
                return report;
            }
            Ok(Maintained::Closed(_)) => {}
            other => panic!("expected the close service's report, got {other:?}"),
        }
    }
    panic!("close service never completed");
}

/// Interleaved ordinary service and certification, which share the
/// underlying cursors, never starve a stage: across funded minimum calls
/// every stage runs repeatedly.
///
/// Bound: the maintenance minimum covers the root attempt and the largest
/// stage minimum, so each call funded with at least it, here `minimum + 3`,
/// runs at least the stage at the cursor, and the cursor moves to the
/// next stage after each stage it runs whatever the other callers did. The
/// service and certification calls leave the persisted cursor where the
/// previous maintenance call left it, and each maintenance call starts
/// there. The stages therefore run in cycle order, each within one run of
/// every other, and `ROUNDS` calls run each of the five stages at least
/// `ROUNDS / 5` times.
#[test]
fn interleaved_callers_do_not_starve_any_stage() {
    interleaved_callers_starve_no_stage(Storage::maintain);
}

/// A maintenance call that does not start at the persisted cursor: it puts
/// the stage cursor back on Fills and then runs production maintenance.
fn maintain_from_the_first_stage(
    storage: &Storage<TestPlatform>,
    budget: &mut WorkBudget,
) -> Result<Maintained, MaintainError> {
    storage.maintain.stage.store(
        MaintainStage::Fills as usize,
        std::sync::atomic::Ordering::Relaxed,
    );
    storage.maintain(budget)
}

#[test]
#[should_panic(expected = "round 1: the call started away from the persisted cursor")]
fn negative_control_a_maintenance_call_that_ignores_the_persisted_cursor_fails_the_start_check() {
    interleaved_callers_starve_no_stage(maintain_from_the_first_stage);
}

/// The interleaved-callers test's history and checks, with `maintain` the
/// call under test: production [`Storage::maintain`] in the record test, the
/// call that ignores the cursor in its control.
fn interleaved_callers_starve_no_stage(
    maintain: impl Fn(&Storage<TestPlatform>, &mut WorkBudget) -> Result<Maintained, MaintainError>,
) {
    const ROUNDS: usize = 50;
    let storage = ready(2);
    fill_big(&storage);
    let minimum = storage.maintain_minimum();
    let mut runs = [0usize; MaintainStage::ALL.len()];
    let mut expected = persisted(&storage);
    for round in 0..ROUNDS {
        storage.service(&mut generous()).unwrap();
        let _ = storage.certify(&mut generous()).unwrap();
        assert_eq!(
            persisted(&storage),
            expected,
            "round {round}: the other callers moved the stage cursor"
        );
        let report = open(maintain(&storage, &mut WorkBudget::new(minimum + 3)));
        assert_eq!(
            report.started_in, expected,
            "round {round}: the call started away from the persisted cursor"
        );
        let (next, _) = contiguous_run(expected, &report);
        for (count, ran) in runs.iter_mut().zip(stages_ran(&report)) {
            *count += usize::from(ran);
        }
        expected = next;
        assert_eq!(persisted(&storage), expected, "round {round}");
    }
    let (low, high) = (runs.iter().min().unwrap(), runs.iter().max().unwrap());
    assert!(
        high - low <= 1,
        "the stages ran out of cycle order: {runs:?}"
    );
    let bound = ROUNDS / MaintainStage::ALL.len();
    for (stage, &count) in MaintainStage::ALL.iter().zip(&runs) {
        assert!(
            count >= bound,
            "{stage:?} ran {count} times, below {bound}: {runs:?}"
        );
    }
}

/// Closing at each stage boundary stops the call with its open report and
/// `more_work`; the next call returns the close service's report without
/// taking the root gate, and drains to `Drained` with every domain empty.
#[test]
fn a_close_at_each_stage_delegates_the_next_call() {
    for stage in MaintainStage::ALL {
        let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(ready(2)));
        publish_big(storage, 1);
        // A retired, uncertified record is pending when close lands.
        publish_big(storage, 2);
        super::attempt_tests::invalidate(storage, &key(2)).unwrap();
        let free_before = storage.pool_report().unwrap().ledger.unwrap().raw.free;
        STORAGE.with(|cell| cell.set(Some(storage)));
        AT.with(|cell| cell.set(Some(stage)));
        INTERPOSE_BEFORE_STAGE.with(|hook| {
            hook.set(Some(|stage| {
                if AT.with(Cell::get) == Some(stage) {
                    STORAGE.with(Cell::get).unwrap().close();
                }
            }))
        });
        let report = maintain(storage);
        INTERPOSE_BEFORE_STAGE.with(|hook| hook.set(None));
        assert!(report.more_work, "{stage:?}");
        // The cursor stays at the boundary the close landed on.
        assert_eq!(persisted(storage), stage);
        // The call started at the first stage: every stage before the
        // boundary ran, and none from it on.
        let ran = stages_ran(&report);
        for (index, &ran) in ran.iter().enumerate() {
            assert_eq!(ran, index < stage as usize, "{stage:?}: {report:?}");
        }
        assert!(storage.is_closed());
        // The root gate is held: a delegated call must not try it.
        let guard = storage.maintain.gate.try_lock().unwrap();
        assert!(matches!(
            storage.maintain(&mut generous()),
            Ok(Maintained::Closed(_))
        ));
        drop(guard);
        drain_closed(storage);
        let domain = storage.domain_report().unwrap();
        assert_eq!(
            (domain.members, domain.detached, domain.in_flight),
            (0, 0, 0)
        );
        // The pending record's custody passed to the close service, which
        // returned its extent.
        let pool = storage.pool_report().unwrap();
        assert_eq!(pool.pending_marks, 0, "{stage:?}");
        let ledger = pool.ledger.unwrap();
        assert_eq!(ledger.slots.retired, 0, "{stage:?}");
        assert!(ledger.raw.free > free_before, "{stage:?}");
        assert_eq!(
            ledger.raw.free,
            UNITS * crate::storage::IO_UNIT,
            "{stage:?}"
        );
    }
}

/// Watermarks are validated with no default: `low_units` below the reserve
/// plus the largest record (here one unit each) or above the volume's units
/// and `min_free_slots` of zero or `O` are refused before any mapping. A storage without watermarks refuses maintenance.
#[test]
fn watermarks_are_required_and_checked() {
    let check = |marks: VolumeWatermarks| {
        let mut config = storage_config(SLOTS);
        config.volume.raw_bytes =
            (UNITS + crate::storage::TEST_METADATA_UNITS as usize) * crate::storage::IO_UNIT;
        config.volume.maintenance = Some(marks);
        config.validate().err()
    };
    for low_units in [0, 1, UNITS as u64 + 1] {
        assert_eq!(
            check(watermarks(low_units, 1)),
            Some(ConfigError::LowUnitsOutOfRange { low_units })
        );
    }
    for slots in [0, SLOTS] {
        assert_eq!(
            check(watermarks(2, slots)),
            Some(ConfigError::MinFreeSlotsOutOfRange {
                min_free_slots: slots
            })
        );
    }
    assert_eq!(check(watermarks(2, 1)), None);
    assert_eq!(check(watermarks(UNITS as u64, SLOTS - 1)), None);
    let unconfigured = storage_with(None);
    assert_eq!(
        unconfigured.maintain(&mut generous()),
        Err(MaintainError::NotConfigured)
    );
}

/// A storage without watermarks has no headroom domain to read:
/// `domain_report` is `None`, and the read leaves the pool gate usable for
/// reservations.
#[test]
fn a_storage_without_watermarks_reports_no_domain() {
    let storage = storage_with(None);
    assert_eq!(storage.domain_report(), None);
    assert!(reserve_big(&storage).is_ok());
}

#[test]
fn a_refused_run_stays_noted_behind_a_shorter_and_an_empty_note_until_a_maintenance_call_reads_it()
{
    for later in [1, 0] {
        let storage = storage_capped(UNITS, Some(watermarks(3, 1)), crate::storage::IO_UNIT + 1);
        assert_eq!(storage.domain_report().unwrap().kept_run, 0);
        storage.await_runs(0, 2, 1);
        storage.await_runs(0, later, 2);
        maintain(&storage);
        let kept = storage.domain_report().unwrap().kept_run;
        assert_eq!(kept, 2, "a note of {later} units behind one of 2");
    }
}

/// The Headroom stage of a call takes the word of an upload that found no run of two units, and the free units of this
/// volume above its marks lie apart. The sweep ahead of that stage reports itself done, and the call still lets no turn
/// pass. The call before it, with no such word, lets turns pass.
#[test]
fn a_call_that_takes_a_refused_run_s_word_lets_no_turn_pass_though_its_sweep_is_done() {
    let storage = storage_capped(UNITS, Some(watermarks(3, 1)), crate::storage::IO_UNIT + 1);
    for n in 1..UNITS as u8 {
        publish_big(&storage, n);
    }
    for n in [2, 4, 6, 8] {
        let removed = storage.invalidate(&key(n), 4, &mut generous()).unwrap();
        assert!(removed.removed.is_some(), "premise");
    }
    let quiet = (0..8)
        .map(|_| maintain(&storage))
        .find(MaintainReport::lets_turns_pass)
        .expect("a call with nothing to work for");
    let domain = quiet.domain.unwrap();
    assert_eq!(
        (domain.kept_run, domain.longest_run, quiet.evicted),
        (0, 1, 0)
    );
    storage.await_runs(0, 2, 1);
    let told = maintain(&storage);
    assert!(told.expiry.ran && told.expiry.done && told.expired == 0);
    assert_eq!(told.domain.unwrap().kept_run, 2);
    assert!(!told.lets_turns_pass(), "{told:?}");
}

/// With members present and zero in-flight units, the headroom step evicts one member at `low_units - 1` free
/// units.
#[test]
fn headroom_runs_below_the_unit_watermark_and_not_at_it() {
    let low = 4;
    let storage = ready(low);
    for n in 1..=(UNITS as u64 - low) as u8 {
        publish_big(&storage, n);
    }
    let at = storage.domain_report().unwrap();
    assert_eq!((at.free_units, at.in_flight_units), (low, 0));
    for _ in 0..20 {
        maintain(&storage);
    }
    assert_eq!(
        storage.maintain_totals().evicted,
        0,
        "evicted at the watermark"
    );
    publish_big(&storage, 100);
    let below = storage.domain_report().unwrap();
    assert_eq!(below.free_units, low - 1);
    let mut calls = 0;
    while storage.maintain_totals().evicted == 0 {
        maintain(&storage);
        calls += 1;
        assert!(calls < 20, "no eviction below the watermark");
    }
    // One eviction's unit in flight or returned brings the sum back to the
    // watermark, and no second eviction follows.
    for _ in 0..20 {
        maintain(&storage);
    }
    assert_eq!(storage.maintain_totals().evicted, 1);
    let after = storage.domain_report().unwrap();
    assert_eq!(after.free_units + after.in_flight_units, low);
    // With no reader pinned, grace and service return the victim: its units
    // leave `in_flight_units` exactly when they rejoin the free units.
    assert_eq!((after.in_flight, after.in_flight_units), (0, 0));
    assert_eq!(after.free_units, low);
}

/// A promise of every claimable unit refuses direct claims, and maintenance
/// evicts while the promise holds, so the volume recovers claimable units
/// beside it. The volume's one 65-unit free run counts one 63-unit charge,
/// so it reads short before the promise as well.
#[test]
fn maintenance_recovers_claimable_units_while_a_promise_holds() {
    // A two-extent object, the largest the storage admits: 63 units and 1.
    let two = EXTENT_PAYLOAD as usize + 1000;
    // Seven units of record behind the four metadata bytes `publish` adds.
    let seven = 7 * crate::storage::IO_UNIT - 300;
    // The one-unit reserve plus the largest object's charge.
    let low = 65;
    let storage = storage_arena(135, Some(watermarks(low, 1)), two, 1, 1, SLOTS);
    for n in 1..=10 {
        super::lookup_tests::publish(&storage, key(n), u64::MAX, &vec![n; seven]);
    }
    let at = storage.domain_report().unwrap();
    assert_eq!((at.free_units, at.claimable_units), (low, low - 1));
    let builder = storage
        .promise(Some(0), Some(two), &mut generous())
        .unwrap();
    assert_eq!(builder.remaining(), low - 1);
    let promised = storage.domain_report().unwrap();
    assert_eq!((promised.free_units, promised.claimable_units), (low, 0));
    assert_eq!(reserve_big(&storage), Err(ReserveError::CleanReserve));
    let mut calls = 0;
    while storage.maintain_totals().evicted == 0 {
        maintain(&storage);
        calls += 1;
        assert!(calls < 20, "no eviction with every claimable unit promised");
    }
    // The victim's units return with no reader pinned, and a direct claim
    // passes again beside the promise.
    for _ in 0..20 {
        maintain(&storage);
    }
    assert!(storage.domain_report().unwrap().claimable_units > 0);
    reserve_big(&storage).unwrap();
    drop(builder);
}

/// Under a pinned reader the evicted extent stays in flight: its units count
/// in `in_flight_units` from the mark until its return, and only then move
/// to the free units. The victim, the oldest resident, spans two units, so
/// the unit count differs from the extent count. The reserve's free unit
/// counts toward the four-unit watermark, leaving three units to recover:
/// two from the victim and one from the one-unit resident.
#[test]
fn in_flight_units_count_an_evicted_extent_until_its_return() {
    let storage = storage_capped(UNITS, Some(watermarks(4, 1)), crate::storage::IO_UNIT + 1);
    let wide = vec![0; crate::storage::IO_UNIT + 1];
    super::lookup_tests::publish(&storage, key(200), u64::MAX, &wide);
    fill_big(&storage);
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    let mut calls = 0;
    while storage.domain_report().unwrap().in_flight_units == 0 {
        maintain(&storage);
        calls += 1;
        assert!(calls < 40, "no eviction reached its mark");
    }
    for _ in 0..10 {
        maintain(&storage);
    }
    let held = storage.domain_report().unwrap();
    assert_eq!(
        (held.in_flight, held.in_flight_units, held.free_units),
        (2, 3, 1)
    );
    drop(protected);
    let mut calls = 0;
    while storage.domain_report().unwrap().in_flight_units != 0 {
        maintain(&storage);
        calls += 1;
        assert!(calls < 40, "the return never cleared the in-flight units");
    }
    let returned = storage.domain_report().unwrap();
    assert_eq!(
        (
            returned.in_flight,
            returned.in_flight_units,
            returned.free_units
        ),
        (0, 0, 4)
    );
}

/// Reports are this call's exact counts and flags come from exact state: a
/// planted maximum in the evicted, short-stage and evicted-unit totals
/// saturates each and leaves the reports of an identical history equal.
#[test]
fn a_saturated_total_changes_no_report() {
    let run = |planted: bool| {
        let mut storage = ready(2);
        storage.install_hasher(crate::index::KeyHasher::with_key_pair(
            0x5eed_0001,
            0x5eed_0002,
        ));
        fill_big(&storage);
        if planted {
            let cursor = &storage.maintain;
            for total in [&cursor.evicted, &cursor.short_stages, &cursor.evicted_units] {
                total.store(u64::MAX, std::sync::atomic::Ordering::Relaxed);
            }
        }
        let reports: Vec<_> = (0..12).map(|_| maintain(&storage)).collect();
        (reports, storage.maintain_totals())
    };
    let (plain, totals) = run(false);
    let (planted, saturated) = run(true);
    assert_eq!(plain, planted);
    let evicted = totals.evicted;
    assert!(evicted > 0);
    assert!(totals.short_stages >= evicted && totals.evicted_units >= evicted);
    assert_eq!(
        (
            saturated.evicted,
            saturated.short_stages,
            saturated.evicted_units
        ),
        (u64::MAX, u64::MAX, u64::MAX)
    );
    assert_eq!(
        plain
            .iter()
            .map(|report| report.evicted as u64)
            .sum::<u64>(),
        evicted
    );
}

/// A busy inner gate is counted and skipped, never waited on: with the pool
/// gate held, the slot, expiry and headroom stages each count it and the
/// cursor still moves past every stage. The expiry stage tries the gate
/// because a resident's deadline has passed; with no deadline at or below
/// the sample it needs no gate and is done without an attempt.
#[test]
fn a_busy_inner_gate_is_counted_and_skipped() {
    let storage = ready(2);
    super::lookup_tests::publish(&storage, key(200), 5, &[9; 100]);
    fill_big(&storage);
    storage.platform.ticks(&[Some(5)]);
    let live = storage.live_pool().unwrap();
    let guard = live.try_lock().unwrap();
    let report = maintain(&storage);
    drop(guard);
    assert!(report.contended >= 3, "{report:?}");
    assert!(report.reclaim.ran && report.expiry.ran && report.headroom.ran);
    assert!(!report.reclaim.done && !report.expiry.done && !report.headroom.done);
    assert_eq!(
        storage
            .maintain
            .stage
            .load(std::sync::atomic::Ordering::Relaxed),
        MaintainStage::Fills as usize,
        "the cursor passed every stage"
    );

    let undated = ready(2);
    fill_big(&undated);
    let live = undated.live_pool().unwrap();
    let guard = live.try_lock().unwrap();
    let report = maintain(&undated);
    drop(guard);
    assert_eq!(report.contended, 2, "{report:?}");
    assert!(report.expiry.ran && report.expiry.done, "{report:?}");
    assert!(!report.reclaim.done && !report.headroom.done);
}

/// A poisoned grace maintenance gate closes admission as certification
/// does: the call reports the stall, and the next call delegates to the
/// close service.
#[test]
fn a_poisoned_grace_gate_closes_admission_and_the_next_call_delegates() {
    let storage = ready(2);
    storage.maintenance_gate().try_lock().unwrap().poison();
    let report = maintain(&storage);
    assert_eq!(
        report.certify_stall,
        Some(super::maintain::CertifyStall::Poisoned)
    );
    assert!(storage.is_closed());
    assert!(matches!(
        storage.maintain(&mut generous()),
        Ok(Maintained::Closed(_))
    ));
}

/// A caller that funds calls only while `more_work` is set still recovers
/// the short volume, whichever stage the cursor starts in.
#[test]
fn funding_while_more_work_recovers_the_short_volume() {
    for start in MaintainStage::ALL {
        let storage = ready(2);
        storage
            .maintain
            .stage
            .store(start as usize, std::sync::atomic::Ordering::Relaxed);
        fill_big(&storage);
        let mut calls = 0;
        while maintain(&storage).more_work {
            calls += 1;
            assert!(calls < 200, "more_work never cleared");
        }
        assert!(reserve_big(&storage).is_ok(), "start {start:?}");
    }
}

/// Funding while `more_work` is set restores reservable capacity at the
/// smallest watermark, the reserve plus the largest record.
#[test]
fn funding_while_more_work_recovers_a_single_unit() {
    let storage = ready(2);
    fill_big(&storage);
    assert!(reserve_big(&storage).is_err());
    let mut calls = 0;
    while maintain(&storage).more_work {
        calls += 1;
        assert!(calls < 200, "more_work never cleared");
    }
    assert!(reserve_big(&storage).is_ok());
}

/// The grace-blocked reading holds at the minimum budget too, where a call
/// runs about one stage: the flag reads the last certification call's
/// outcome, not only this call's.
#[test]
fn a_blocked_grace_is_reported_to_a_minimally_funded_caller() {
    let storage = ready(3);
    fill_big(&storage);
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    for _ in 0..60 {
        maintain(&storage);
    }
    let minimum = storage.maintain_minimum();
    let mut saw = false;
    for _ in 0..40 {
        let report = open(storage.maintain(&mut WorkBudget::new(minimum)));
        saw |= report.headroom.ran && report.domain.is_some() && report.blocked_by_readers_or_io;
    }
    assert!(saw);
    drop(protected);
}

/// Every eviction and expiry a report counts is one extent newly in flight:
/// with grace held by a pinned reader nothing returns, so the domain's
/// in-flight count, read independently under the pool gate, rises by
/// exactly the report's removals on every call. Removals stop at the
/// target less the reserve unit the full volume keeps free.
#[test]
fn report_counts_equal_the_in_flight_the_ledger_shows() {
    let storage = ready(6);
    fill_big(&storage);
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    let mut removed = 0;
    for _ in 0..30 {
        let before = storage.domain_report().unwrap().in_flight;
        let report = maintain(&storage);
        let after = storage.domain_report().unwrap().in_flight;
        assert_eq!(
            after - before,
            report.evicted + report.expired,
            "{report:?}"
        );
        removed += report.evicted;
    }
    assert!(removed >= 5);
    drop(protected);
}

/// With the era at the certificate, the certify stage decides from its
/// reads and leaves the grace gate alone, so a held gate goes unnoticed;
/// once a retirement raises the era, the stage tries the gate and records
/// it busy.
#[test]
fn certification_at_the_certificate_tries_no_gate() {
    let storage = ready(2);
    let id = super::lookup_tests::publish(&storage, key(1), u64::MAX, &[1; 20]);
    while maintain(&storage).more_work {}
    let grace = storage.maintenance_gate().try_lock().unwrap();
    let report = maintain(&storage);
    assert_eq!(
        (report.certify_stall, report.contended, report.certify.done),
        (Some(super::maintain::CertifyStall::NoProgress), 0, true),
        "{report:?}"
    );
    super::lookup_tests::remove(&storage, &key(1), id);
    let report = maintain(&storage);
    assert_eq!(
        (report.certify_stall, report.contended, report.certify.done),
        (Some(super::maintain::CertifyStall::Busy), 1, false),
        "{report:?}"
    );
    drop(grace);
    let report = maintain(&storage);
    assert_eq!(report.certify_stall, None, "the pass certifies: {report:?}");
}

/// A held shard gate and a held grace gate are counted and skipped: fill
/// service and certification record the busy attempt, and the cursor moves
/// on to the next stage.
#[test]
fn busy_shard_and_grace_gates_are_counted_and_skipped() {
    let storage = ready(2);
    // A live attempt occupies a record, so the table needs its gated pass.
    let attempt = super::attempt_tests::begin(&storage, &key(1)).unwrap();
    let shard = super::attempt_tests::gate(&storage).try_lock().unwrap();
    let grace = storage.maintenance_gate().try_lock().unwrap();
    let report = maintain(&storage);
    drop((shard, grace));
    assert!(report.fills.ran && !report.fills.done);
    assert_eq!(report.fill_tables, 1);
    assert_eq!(
        report.certify_stall,
        Some(super::maintain::CertifyStall::Busy)
    );
    assert!(report.contended >= 2, "{report:?}");
    assert!(report.headroom.ran, "the stages after them still ran");
    attempt.abort();
}

/// Slot pressure under blocked grace: with free slots below the watermark,
/// headroom evicts until free plus in-flight slots reach it and then stops,
/// within the watermarks' bound.
#[test]
fn slot_pressure_evicts_up_to_the_slot_watermark_and_stops() {
    let min_free_slots = SLOTS - 10;
    let storage = storage_with(Some(watermarks(2, min_free_slots)));
    let published = fill_big(&storage).len();
    assert!(SLOTS - published < min_free_slots);
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    for _ in 0..80 {
        maintain(&storage);
        let domain = storage.domain_report().unwrap();
        assert!(domain.in_flight <= 1 + 1 + min_free_slots + 1, "{domain:?}");
    }
    let domain = storage.domain_report().unwrap();
    assert!(
        domain.free_slots + domain.in_flight >= min_free_slots,
        "{domain:?}"
    );
    let stopped = storage.maintain_totals().evicted;
    for _ in 0..10 {
        maintain(&storage);
    }
    assert_eq!(storage.maintain_totals().evicted, stopped);
    drop(protected);
}

/// The blocked reading clears once grace moves: with the pinned reader gone,
/// certification advances, the in-flight extents return, and no later call
/// reports blocked.
#[test]
fn the_blocked_reading_clears_once_grace_moves() {
    let storage = ready(3);
    fill_big(&storage);
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    for _ in 0..40 {
        maintain(&storage);
    }
    drop(protected);
    for _ in 0..20 {
        maintain(&storage);
    }
    for _ in 0..10 {
        assert!(!maintain(&storage).blocked_by_readers_or_io);
    }
    assert!(reserve_big(&storage).is_ok());
}

/// A poisoned pool gate is counted and skipped for good: a caller that funds
/// while `more_work` is set stops after a clean run instead of spinning.
#[test]
fn a_poisoned_pool_gate_does_not_hold_more_work_forever() {
    let storage = ready(2);
    let live = storage.live_pool().unwrap();
    // A holder that panics poisons the gate.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _held = live.try_lock().unwrap();
        panic!("a holder panicked");
    }));
    assert!(live.try_lock().is_err());
    let mut calls = 0;
    while maintain(&storage).more_work {
        calls += 1;
        assert!(calls < 50, "more_work never cleared");
    }
}

/// After a quiet stretch reported done, a volume that falls short is found
/// again: each "done" starts a new run, so a caller that funds after
/// `CleanReserve` and while `more_work` is set reaches the short domain.
#[test]
fn a_volume_short_after_a_quiet_stretch_is_recovered() {
    for start in 0..2 {
        let storage = ready(2);
        let mut calls = 0;
        while maintain(&storage).more_work {
            calls += 1;
            assert!(calls < 50);
        }
        fill_big(&storage);
        assert!(reserve_big(&storage).is_err());
        let mut calls = 0;
        while maintain(&storage).more_work {
            calls += 1;
            assert!(calls < 200);
        }
        assert!(reserve_big(&storage).is_ok(), "start {start}");
    }
}

/// A short volume whose candidates sit in a poisoned shard never commits: the
/// refusal is counted, and a caller funding while `more_work` is set stops.
#[test]
fn a_poisoned_shard_gate_does_not_hold_more_work_forever() {
    let storage = ready(2);
    fill_big(&storage);
    super::attempt_tests::gate(&storage)
        .try_lock()
        .unwrap()
        .poison();
    let mut calls = 0;
    let mut contended = 0;
    loop {
        let report = maintain(&storage);
        contended += report.contended;
        if !report.more_work {
            break;
        }
        calls += 1;
        assert!(calls < 50, "more_work never cleared");
    }
    assert!(contended > 0);
    assert_eq!(storage.maintain_totals().evicted, 0);
}

/// Headroom reaches a healthy shard's members when a poisoned shard of two
/// holds the two oldest: a caller funding while `more_work` is set evicts
/// one of them before `more_work` clears.
#[test]
fn a_poisoned_shard_leaves_more_work_while_a_healthy_shard_can_evict() {
    let storage = storage_sharded(
        UNITS,
        Some(watermarks(2, 1)),
        storage_config(SLOTS).body_cap,
        2,
    );
    let poisoned = |n: u8| storage.route(&key(n)).unwrap().shard() == ShardIndex(0);
    let oldest: Vec<u8> = (1..=u8::MAX).filter(|&n| poisoned(n)).take(2).collect();
    for &n in &oldest {
        publish_big(&storage, n);
    }
    // The storage draws its hash keys, so a key's shard is known only from its route. The fill opens with
    // a key that routes to the healthy shard, chosen as the two oldest are, and goes on in key order.
    let first = (1..=u8::MAX).find(|&n| !poisoned(n)).unwrap();
    let mut fill = std::iter::once(first).chain((1..=u8::MAX).filter(|&n| n != first));
    let mut healthy = 0;
    while storage.pool_report().unwrap().ledger.unwrap().raw.free != RESERVE {
        let next = fill.next().unwrap();
        if !oldest.contains(&next) {
            publish_big(&storage, next);
            healthy += usize::from(!poisoned(next));
        }
    }
    assert!(
        healthy > 0,
        "the fill placed no member in the healthy shard"
    );
    super::attempt_tests::gate(&storage)
        .try_lock()
        .unwrap()
        .poison();
    let mut calls = 0;
    while maintain(&storage).more_work {
        calls += 1;
        assert!(calls < 50, "more_work never cleared");
    }
    assert!(
        storage.maintain_totals().evicted >= 1,
        "maintenance reported no work while a healthy shard's member could evict"
    );
}

/// A headroom commit refused by a poisoned shard still reports what its
/// selection retained: the counts equal those of the same selection over a
/// healthy shard, where the commit evicts.
#[test]
fn a_poisoned_commit_reports_its_selections_counts() {
    let first_big_eviction = |poison: bool| {
        let storage = ready(2);
        let keys = fill_big(&storage);
        let mut reader = storage.register().unwrap();
        let candidate = keys[keys.len() - 2];
        let leases: Vec<_> = (keys.iter())
            .filter(|&&n| n != candidate)
            .map(|&n| lookup(&mut reader, &key(n), RETRIES).unwrap())
            .collect();
        if poison {
            super::attempt_tests::gate(&storage)
                .try_lock()
                .unwrap()
                .poison();
        }
        let report = (0..8)
            .map(|_| maintain(&storage))
            .find(|report| report.headroom.visited > 0 && report.domain.is_some())
            .expect("headroom selects in the short volume");
        drop(leases);
        report
    };
    let counts = |report: &MaintainReport| {
        (
            report.held,
            report.unpublished,
            report.detached_seen,
            report.stale_marks,
        )
    };
    let healthy = first_big_eviction(false);
    let poisoned = first_big_eviction(true);
    assert_eq!((healthy.evicted, poisoned.evicted), (1, 0));
    assert!(healthy.held > 0);
    assert_eq!(counts(&poisoned), counts(&healthy));
}

/// An expiry commit refused `Corrupt` counts as contended, as a headroom
/// commit's does, and leaves the stage unfinished: the report says the shard
/// was poisoned and nothing was expired.
#[test]
fn a_corrupt_expiry_commit_is_counted() {
    let storage = ready(2);
    // Deadline 1 at the sticky sample 1: expired by equality.
    super::lookup_tests::publish(&storage, key(1), 1, &[1; 100]);
    // A found pair with `V` zero refuses removal `Corrupt`.
    super::attempt_tests::shard_control(&storage)
        .visible
        .store(0, std::sync::atomic::Ordering::Relaxed);
    storage.pool().ask_sweep();
    let report = maintain(&storage);
    assert!(report.expiry.visited > 0, "{report:?}");
    assert_eq!(report.expired, 0, "{report:?}");
    assert!(report.contended > 0, "{report:?}");
    assert!(!report.expiry.done, "{report:?}");
}

/// A headroom commit that finds the shard gate busy counts as contended and
/// leaves the stage unfinished.
#[test]
fn a_contended_headroom_commit_leaves_the_stage_unfinished() {
    let storage = ready(2);
    fill_big(&storage);
    storage.maintain.stage.store(
        MaintainStage::Headroom as usize,
        std::sync::atomic::Ordering::Relaxed,
    );
    let shard = super::attempt_tests::gate(&storage).try_lock().unwrap();
    let report = open(storage.maintain(&mut WorkBudget::new(storage.maintain_minimum())));
    drop(shard);
    assert!(
        report.headroom.ran && report.headroom.visited > 0,
        "{report:?}"
    );
    assert_eq!(report.evicted, 0, "{report:?}");
    assert!(report.contended > 0 && !report.headroom.done, "{report:?}");
}

/// Headroom's predicate is charged only once its pool gate opens: a busy
/// gate costs the attempt alone, as every inner gate does. The call is
/// closed at the next stage so nothing else is charged.
#[test]
fn a_busy_pool_gate_charges_headroom_only_the_attempt() {
    let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(ready(2)));
    storage.maintain.stage.store(
        MaintainStage::Headroom as usize,
        std::sync::atomic::Ordering::Relaxed,
    );
    STORAGE.with(|cell| cell.set(Some(storage)));
    AT.with(|cell| cell.set(Some(MaintainStage::Fills)));
    INTERPOSE_BEFORE_STAGE.with(|hook| {
        hook.set(Some(|stage| {
            if AT.with(Cell::get) == Some(stage) {
                STORAGE.with(Cell::get).unwrap().close();
            }
        }))
    });
    let live = storage.live_pool().unwrap();
    let held = live.lock().unwrap();
    let mut spent = generous();
    let report = open(storage.maintain(&mut spent));
    drop(held);
    INTERPOSE_BEFORE_STAGE.with(|hook| hook.set(None));
    assert_eq!(
        (report.started_in, report.contended),
        (MaintainStage::Headroom, 1),
        "{report:?}"
    );
    // The root gate's attempt and the pool gate's.
    assert_eq!(
        spent.counters().coordination_attempts,
        2,
        "{:?}",
        spent.counters()
    );
    assert_eq!(spent.counters().comparisons, 0, "{:?}", spent.counters());
}

/// One volume and one shard: `cover` is one, so one clean call
/// reports done. An expiry candidate invalidated between selection and
/// commit is `Absent`, and the sweep stopped at it, so the call still has
/// work: the expired resident behind it is unvisited.
#[test]
fn an_absent_expiry_commit_keeps_more_work() {
    let storage: &'static Storage<TestPlatform> =
        Box::leak(Box::new(storage_on(4, Some(watermarks(2, 1)))));
    super::lookup_tests::publish(storage, key(1), 10 * 1_000_000_000, &[1; 100]);
    super::lookup_tests::publish(storage, key(2), 10 * 1_000_000_000, &[2; 100]);
    // Settle every other stage before the deadline passes.
    let mut calls = 0;
    while maintain(storage).more_work {
        calls += 1;
        assert!(calls < 50, "more_work never cleared");
    }
    storage.platform.ticks(&[Some(10 * 1_000_000_000)]);
    storage.pool().ask_sweep();
    STORAGE.with(|cell| cell.set(Some(storage)));
    super::evict::INTERPOSE_BEFORE_COMMIT.with(|hook| {
        hook.set(Some(|| {
            let storage = STORAGE.with(Cell::get).unwrap();
            super::attempt_tests::invalidate(storage, &key(1)).unwrap();
        }))
    });
    let report = maintain(storage);
    assert_eq!(report.expired, 0, "{report:?}");
    assert!(report.more_work, "{report:?}");
}

/// Extents returned between headroom's call and its selection hold satisfy
/// the watermark first: the stage decides from the state its selection
/// holds, so no resident is evicted.
#[test]
fn headroom_decides_from_the_state_its_selection_holds() {
    let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(ready(2)));
    fill_big(storage);
    storage.maintain.stage.store(
        MaintainStage::Headroom as usize,
        std::sync::atomic::Ordering::Relaxed,
    );
    STORAGE.with(|cell| cell.set(Some(storage)));
    INTERPOSE_BEFORE_HEADROOM_SELECT.with(|hook| {
        hook.set(Some(|| {
            let storage = STORAGE.with(Cell::get).unwrap();
            for n in [1, 2] {
                super::attempt_tests::invalidate(storage, &key(n)).unwrap();
            }
            let _ = storage.certify(&mut generous()).unwrap();
            storage.service(&mut generous()).unwrap();
        }))
    });
    let report = maintain(storage);
    assert!(report.headroom.ran && report.domain.is_some(), "{report:?}");
    assert_eq!(report.evicted, 0, "{report:?}");
}

/// The minimum is a property of the configuration: it reads no mapping, so
/// a drained owner still answers it, with the value it gave while live.
#[test]
fn the_minimum_survives_finalization() {
    let mut storage = ready(2);
    let minimum = storage.maintain_minimum();
    storage.close();
    drain_closed(&storage);
    assert_eq!(
        super::test_platform::finalize(&mut storage),
        Ok(Finalization::Drained)
    );
    assert_eq!(storage.maintain_minimum(), minimum);
}

/// A stale pending mark applied by headroom's selection hold is counted even
/// when the domain meets its watermarks and no victim is chosen.
#[test]
fn a_stale_mark_is_counted_on_satisfied_headroom() {
    let storage = ready(2);
    storage.maintain.stage.store(
        MaintainStage::Headroom as usize,
        std::sync::atomic::Ordering::Relaxed,
    );
    // A mark for an incarnation slot 0 never had: stale when applied.
    storage.live_pool().unwrap().pending_mark().set(0, u32::MAX);
    let report = open(storage.maintain(&mut WorkBudget::new(storage.maintain_minimum())));
    assert_eq!(report.started_in, MaintainStage::Headroom);
    assert!(report.headroom.done && report.evicted == 0, "{report:?}");
    assert_eq!(report.stale_marks, 1, "{report:?}");
}

pub(super) fn persisted(storage: &Storage<TestPlatform>) -> MaintainStage {
    MaintainStage::ALL[storage
        .maintain
        .stage
        .load(std::sync::atomic::Ordering::Relaxed)]
}

pub(super) fn stages_ran(report: &MaintainReport) -> [bool; 5] {
    [
        report.fills.ran,
        report.certify.ran,
        report.reclaim.ran,
        report.expiry.ran,
        report.headroom.ran,
    ]
}

fn contiguous_run(start: MaintainStage, report: &MaintainReport) -> (MaintainStage, usize) {
    let ran = stages_ran(report);
    let mut next = start as usize;
    let mut count = 0;
    while count < 5 && ran[next % 5] {
        next += 1;
        count += 1;
    }
    assert!(count >= 1, "{start:?}: {report:?}");
    assert_eq!(
        ran.iter().filter(|&&r| r).count(),
        count,
        "{start:?}: a stage outside the run ran: {report:?}"
    );
    (MaintainStage::ALL[next % 5], count)
}

/// From every persisted start, calls funded at the maintenance minimum run
/// a contiguous run of stages in the cycle Fills, Certify, Reclaim, Expiry,
/// Headroom, stop in front of the first they cannot fund with CPU named as
/// the short dimension, and persist that stage, where the next call starts;
/// within five calls every stage runs. On this full volume Expiry and
/// Headroom hold the largest stage minimum, so a call from any other start
/// has spent part of its allowance when it reaches Expiry and stops there;
/// a call from Expiry finds nothing expired and may fund the whole cycle.
#[test]
fn every_start_visits_every_stage_in_cycle_order() {
    for start in MaintainStage::ALL {
        let storage = ready(2);
        fill_big(&storage);
        let minimum = storage.maintain_minimum();
        storage
            .maintain
            .stage
            .store(start as usize, std::sync::atomic::Ordering::Relaxed);
        let mut visited = [false; 5];
        let mut expected = start;
        let mut stopped = 0;
        for call in 0..5 {
            assert_eq!(persisted(&storage), expected, "{start:?} call {call}");
            let report = open(storage.maintain(&mut WorkBudget::new(minimum)));
            assert_eq!(report.started_in, expected);
            let (next, count) = contiguous_run(expected, &report);
            for position in 0..count {
                visited[(expected as usize + position) % 5] = true;
            }
            if count < 5 {
                stopped += 1;
                assert_eq!(report.stopped_by, Some(BudgetDimension::Cpu), "{report:?}");
                assert!(
                    report.budget_exhausted && report.more_work,
                    "DEBUG {minimum} {:?} {report:?}",
                    storage.stage_minima()
                );
            }
            expected = next;
            assert_eq!(persisted(&storage), expected, "{start:?} call {call}");
        }
        assert!(visited.iter().all(|&v| v), "{start:?}: {visited:?}");
        assert!(
            stopped > 0 || start == MaintainStage::Expiry,
            "{start:?}: no call funded at the minimum stopped for its allowance"
        );
    }
}

/// A call that returns extents reports their full charged bytes, header,
/// payload and padding, computed here from each record's layout, and debits
/// no operation and no transfer byte from an allowance that has both.
#[test]
fn reclaimed_bytes_are_the_full_extents_returned_and_no_io_is_debited() {
    let storage = storage_capped(UNITS, Some(watermarks(3, 1)), crate::storage::IO_UNIT + 1);
    // The last body's 4,092-byte payload fits one unit while its header
    // pushes the record to two, so payload-only rounding falls short.
    let bodies = [
        vec![1u8; 100],
        vec![2u8; crate::storage::IO_UNIT + 1],
        vec![3u8; 3000],
        vec![4u8; crate::storage::IO_UNIT - 8],
    ];
    let (mut expected, mut payloads, mut payload_units) = (0, 0, 0);
    for (n, body) in bodies.iter().enumerate() {
        let k = key(50 + n as u8);
        super::lookup_tests::publish(&storage, k, u64::MAX, body);
        let payload = 4 + body.len();
        payloads += payload;
        payload_units += payload.div_ceil(crate::storage::IO_UNIT) * crate::storage::IO_UNIT;
        let header = 108 + 4 * (payload.div_ceil(8192) + 1);
        expected += (header + payload).div_ceil(crate::storage::IO_UNIT) * crate::storage::IO_UNIT;
        super::attempt_tests::invalidate(&storage, &k).unwrap();
    }
    let mut budget = WorkBudget::with_io(1 << 16, 8, 1 << 20);
    let report = open(storage.maintain(&mut budget));
    assert!(report.certify.ran && report.reclaim.ran);
    assert_eq!(report.reclaimed_bytes, expected, "{report:?}");
    assert!(expected > payloads, "header and padding count");
    assert!(
        expected > payload_units,
        "the header counts toward the units"
    );
    assert_eq!((report.operations, report.transfer_bytes), (0, 0));
    assert_eq!((budget.operations_used(), budget.bytes_used()), (0, 0));
    assert_eq!(report.evicted, 0);
    assert_eq!(settled_without_io(&storage), (0, 0));
    // Nothing is left to return.
    assert_eq!(maintain(&storage).reclaimed_bytes, 0);
}

/// Each call starts with an allowance of eight storage commands and twice the volume's bytes, so the
/// zero-debit assertions distinguish a stage that debits nothing from an exhausted allowance.
fn settled_without_io(storage: &Storage<TestPlatform>) -> (usize, usize) {
    let (mut evicted, mut reclaimed) = (0, 0);
    for call in 0..64 {
        let mut budget = WorkBudget::with_io(1 << 16, 8, 2 * UNITS * crate::storage::IO_UNIT);
        let report = open(storage.maintain(&mut budget));
        assert_eq!(
            (report.operations, report.transfer_bytes),
            (0, 0),
            "call {call}: {report:?}"
        );
        assert_eq!(
            (budget.operations_used(), budget.bytes_used()),
            (0, 0),
            "call {call}: {report:?}"
        );
        evicted += report.evicted;
        reclaimed += report.reclaimed_bytes;
        if !report.more_work {
            return (evicted, reclaimed);
        }
    }
    panic!("maintenance still reports more work after 64 calls");
}

/// The run starts at `RESERVE` free bytes under `ready(3)`, so Headroom evicts residents and Reclaim
/// returns their extents by the time maintenance settles, which can take several calls.
#[test]
fn headroom_eviction_and_its_reclaim_debit_no_io() {
    let storage = ready(3);
    fill_big(&storage);
    let free = || storage.pool_report().unwrap().ledger.unwrap().raw.free;
    let before = free();
    assert_eq!(before, RESERVE);
    let (evicted, reclaimed) = settled_without_io(&storage);
    assert!(evicted > 0, "Headroom evicted a resident");
    assert!(reclaimed > 0, "Reclaim returned an evicted extent");
    assert_eq!(reclaimed, free() - before);
}

/// Grace held by a pinned reader keeps evicted extents in flight. With the
/// eight-unit target above the seven free units nine one-unit objects
/// leave, and the 35-slot target above their 31 free slots, the first
/// in-flight unit meets the unit target while the slot target stays short;
/// two headroom stages commit the four victims the slot target takes, two each.
/// Headroom eviction stops when free plus in-flight slots reach the slot
/// target.
#[test]
fn headroom_commits_victims_up_to_the_slot_target_and_an_expired_member_stands_once_the_targets_are_met()
 {
    let min_free_slots = SLOTS - 5;
    let storage = storage_with(Some(watermarks(8, min_free_slots)));
    for n in 1..=8u8 {
        super::lookup_tests::publish(&storage, key(n), u64::MAX, &[n; 100]);
    }
    super::lookup_tests::publish(&storage, key(99), 5 * 1_000_000_000, &[9; 100]);
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    let first = maintain(&storage);
    let mut evictions = first.evicted;
    for _ in 1..60 {
        evictions += maintain(&storage).evicted;
    }
    // The first victim meets the unit target; the slot target takes four.
    let domain = storage.domain_report().unwrap();
    assert_eq!((first.evicted, evictions), (2, 4), "{domain:?}");
    assert_eq!((domain.in_flight, domain.in_flight_units), (4, 4));
    assert_eq!(domain.free_units + domain.in_flight_units, 11);
    assert_eq!(domain.free_slots + domain.in_flight, min_free_slots);
    let before = storage.maintain_totals().evicted;
    for _ in 0..10 {
        assert_eq!(maintain(&storage).evicted, 0);
    }
    assert_eq!(storage.maintain_totals().evicted, before);
    storage.platform.ticks(&[Some(6 * 1_000_000_000)]);
    let mut expired = 0;
    for _ in 0..10 {
        expired += maintain(&storage).expired;
    }
    assert_eq!(expired, 0);
    assert_eq!(storage.expired_in_place(), Some(1));
    drop(protected);
}

/// With `p` members held at the tail and each headroom stage funded for
/// `v < p + 1` visits, the first eligible member is committed within
/// `ceil((p + 1) / v)` funded headroom stages; after the holds end, a
/// contention-free run of funded calls returns every retired extent within
/// a bound derived from the volume.
#[test]
fn a_funded_headroom_stage_passes_a_held_prefix_within_the_call_bound() {
    for extra in [0usize, 1, 2] {
        let storage = ready(2);
        let keys = fill_big(&storage);
        // The maintenance minimum funds every stage, so a headroom stage
        // funded at least that far affords `v` visits; `p` exceeds it.
        let headroom = storage.stage_minima()[MaintainStage::Headroom as usize];
        let per_visit = super::evict::SELECT_PER_VISIT;
        let funded = storage.maintain_minimum() + extra * per_visit;
        let v = (funded - 1 - headroom) / per_visit + 1;
        let p = v + 1 + extra;
        assert!(p < keys.len(), "the fixture holds {} members", keys.len());
        let mut reader = storage.register().unwrap();
        let held: Vec<_> = keys[..p]
            .iter()
            .map(|&n| lookup(&mut reader, &key(n), RETRIES).unwrap())
            .collect();
        let bound = (p + 1).div_ceil(v);
        let mut stages = 0;
        loop {
            storage.maintain.stage.store(
                MaintainStage::Headroom as usize,
                std::sync::atomic::Ordering::Relaxed,
            );
            let report = open(storage.maintain(&mut WorkBudget::new(funded)));
            assert!(report.headroom.ran);
            stages += 1;
            if report.evicted == 1 {
                break;
            }
            assert!(stages < bound, "p {p} v {v}: past {bound} stages");
        }
        assert!(stages <= bound, "p {p} v {v}: {stages} > {bound}");
        // The victim is the first member behind the held prefix.
        assert!(lookup(&mut reader, &key(keys[p]), RETRIES).is_err());
        drop(lookup(&mut reader, &key(keys[p + 1]), RETRIES).unwrap());
        drop(held);
        // Recovery: every slot is serviced within two full passes of
        // funded calls once nothing holds a right.
        let limit = 2 * MaintainStage::ALL.len() * (SLOTS + 1);
        let mut calls = 0;
        while storage.pool_report().unwrap().ledger.unwrap().slots.retired != 0 {
            maintain(&storage);
            calls += 1;
            assert!(calls <= limit, "p {p} v {v}: recovery past {limit} calls");
        }
    }
}

/// A sixteen-shard volume with nothing parked, retired or filling. One
/// funded call covers every shard's fill table and reports no more work on
/// its own, so the caller may rest; the first call may certify first.
#[test]
fn a_funded_call_covers_every_shard_and_reports_no_more_work() {
    const WIDE: usize = 1024;
    let storage = wide_storage(WIDE, 4);
    let fund = storage.maintain_minimum().max(1 << 12);
    let mut done_at = None;
    for call in 0..4 {
        let report = open(storage.maintain(&mut WorkBudget::new(fund)));
        assert_eq!(report.fill_tables, 16, "{report:?}");
        assert_eq!(report.fills.visited, 16 * 4, "every record sighted");
        assert!(report.fills.done, "{report:?}");
        assert_eq!(report.contended, 0, "no gate was tried: {report:?}");
        assert!(
            report.reclaim.visited < WIDE,
            "each call walks only part of the slot table"
        );
        if !report.more_work {
            done_at = Some(call);
            break;
        }
    }
    assert!(done_at.is_some_and(|at| at <= 1), "{done_at:?}");
    // Each done starts a new run: every further funded call covers all
    // sixteen tables and reports done again.
    for _ in 0..3 {
        let report = open(storage.maintain(&mut WorkBudget::new(fund)));
        assert_eq!(report.fill_tables, 16, "{report:?}");
        assert!(!report.more_work, "{report:?}");
    }
}

/// An allowance that funds part of the Fills run covers a prefix of the
/// shards per call and leaves the cursor on the next, so the calls report
/// more work until their coverage since the last done reaches every shard.
#[test]
fn a_run_cut_short_covers_the_shards_over_consecutive_calls() {
    let storage = wide_storage(1024, 4);
    // Settle the first certification with a full allowance.
    let mut calls = 0;
    while open(storage.maintain(&mut WorkBudget::new(1 << 12))).more_work {
        calls += 1;
        assert!(calls < 4);
    }
    // Room past the maintenance minimum for a few sighted tables of four
    // records, each charged one visit per record.
    let fund = storage.maintain_minimum() + 6 * 4 + 16;
    let mut covered = 0;
    let mut dones = 0;
    for call in 0..40 {
        let report = open(storage.maintain(&mut WorkBudget::new(fund)));
        assert!(
            (1..16).contains(&report.fill_tables),
            "call {call} covered {} tables: {report:?}",
            report.fill_tables
        );
        assert_eq!(report.fills.visited, 4 * report.fill_tables, "{report:?}");
        covered += report.fill_tables;
        assert_eq!(
            report.more_work,
            covered < 16,
            "call {call} covered {covered} since the last done: {report:?}"
        );
        if !report.more_work {
            covered = 0;
            dones += 1;
        }
    }
    assert!(dones >= 2, "{dones} dones in forty calls");
}

/// The sighting leaves a table with an occupied record to its gated pass:
/// a live attempt is retained, and once it departs the pass releases it.
#[test]
fn an_occupied_table_takes_its_gated_pass_and_a_departed_record_is_released() {
    let storage = wide_storage(1024, 4);
    let fund = 1 << 12;
    while open(storage.maintain(&mut WorkBudget::new(fund))).more_work {}
    let k = key(9);
    let attempt = super::attempt_tests::begin(&storage, &k).unwrap();
    let shard = storage.route(&k).unwrap().shard();
    let report = open(storage.maintain(&mut WorkBudget::new(fund)));
    assert_eq!(report.fill_tables, 16);
    // The occupied table takes its pass with no sighting ahead of it, and the pass
    // counts the records.
    assert_eq!(report.fills.visited, 16 * 4, "{report:?}");
    assert_eq!(report.contended, 0, "{report:?}");
    assert!(report.fills.done && !report.more_work, "{report:?}");
    assert_eq!(fill_records(&storage, shard).len(), 4);
    assert_eq!(
        fill_records(&storage, shard)
            .iter()
            .filter(|record| **record != super::fill::Record::Free)
            .count(),
        1,
        "the live attempt stays"
    );
    attempt.abort();
    let report = open(storage.maintain(&mut WorkBudget::new(fund)));
    assert_eq!(report.fills.visited, 16 * 4, "{report:?}");
    assert!(
        fill_records(&storage, shard)
            .iter()
            .all(|record| *record == super::fill::Record::Free),
        "the departed record was released"
    );
    let report = open(storage.maintain(&mut WorkBudget::new(fund)));
    assert_eq!(report.fills.visited, 16 * 4, "every table is sighted again");
}

/// The Fills run looks at each record of a table once: a table with an occupied record is charged its pass alone.
#[test]
fn an_occupied_table_is_charged_one_visit_a_record() {
    let storage = wide_storage(1024, 4);
    let visits = || {
        let mut budget = WorkBudget::new(1 << 12);
        let report = open(storage.maintain(&mut budget));
        assert_eq!((report.fill_tables, report.fills.visited), (16, 16 * 4));
        (budget.counters().visits, report.reclaim.visited)
    };
    while open(storage.maintain(&mut WorkBudget::new(1 << 12))).more_work {}
    let free = visits();
    let attempt = super::attempt_tests::begin(&storage, &key(9)).unwrap();
    assert_eq!(visits(), free);
    attempt.abort();
}

#[test]
fn every_allowance_that_funds_a_full_cycle_reaches_done() {
    let storage = wide_storage(1024, 32);
    let cycle: usize = storage.stage_minima().iter().sum();
    for fund in cycle..cycle + 512 {
        let reached =
            (0..4 * 16).any(|_| !open(storage.maintain(&mut WorkBudget::new(fund))).more_work);
        assert!(reached, "allowance {fund} never reported done");
    }
}

/// Each shard without a fill table costs the Fills run one visit.
#[test]
fn a_shard_without_a_fill_table_is_charged_to_the_run() {
    let storage = wide_storage(1024, 0);
    let minima = storage.stage_minima();
    let reserve: usize = minima[MaintainStage::Fills as usize + 1..].iter().sum();
    let report = open(storage.maintain(&mut WorkBudget::new(1 + reserve + 3)));
    assert_eq!(report.started_in, MaintainStage::Fills);
    assert_eq!(report.fill_tables, 3, "{report:?}");
    assert!(report.fills.done && report.reclaim.ran, "{report:?}");
    assert_eq!(report.fills.visited, 0, "no record was examined");
}

fn wide_storage(slots: usize, records: usize) -> Storage<TestPlatform> {
    use super::publish_tests::storage_from;
    let limits = [crate::index::shard_room(slots, 16); 16];
    let fills = [records; 16];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume(1 << 30, slots);
    volume.maintenance = Some(VolumeWatermarks {
        low_units: 64,
        min_free_slots: 1,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    });
    let config = StorageConfig {
        metadata_cap: Some(64),
        engine_budget: 1 << 30,
        volume,
        ..storage_config(slots)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
}

/// Every record of `shard`'s fill table, decoded against its next serial.
fn fill_records(storage: &Storage<TestPlatform>, shard: ShardIndex) -> Vec<super::fill::Record> {
    let table = storage
        .fill_table(shard)
        .expect("a live storage whose shard has a fill table");
    // SAFETY: `fill_table` returned, so the storage is live and its root mapping is owned and initialized; the
    // shared borrow of the storage keeps the mapping owned, and the unsafe block reads only atomics.
    let (states, control) = unsafe {
        (
            table.states.as_slice(&storage.root),
            &table.control.as_slice(&storage.root)[0],
        )
    };
    let next = control.next_serial.load();
    states
        .iter()
        .map(|state| {
            super::fill::decode(state.load(std::sync::atomic::Ordering::Acquire), next).unwrap()
        })
        .collect()
}

/// `fill_records` panics at its `fill_table` lookup before it borrows records from a drained storage's root
/// mapping.
#[test]
fn the_fill_record_reader_refuses_a_drained_storage_ahead_of_its_root_mapping() {
    let storage = super::attempt_tests::drained(2);
    assert_eq!(
        super::attempt_tests::refusal(|| fill_records(&storage, ShardIndex(0))),
        "a live storage whose shard has a fill table"
    );
}

/// The retired allowance `T` equal to the largest object's charge
/// validates, and one unit short refuses.
#[test]
fn a_retired_allowance_of_the_largest_charge_validates_and_one_unit_short_refuses() {
    let cmax = storage_config(SLOTS)
        .validate()
        .unwrap()
        .largest_geometry()
        .total_units();
    let config = |retired_units| {
        let mut volume = crate::storage::test_volume(UNITS * crate::storage::IO_UNIT, SLOTS);
        volume.maintenance = Some(VolumeWatermarks {
            low_units: 2,
            min_free_slots: 1,
            retired_units,
            apart_units: u64::MAX,
            read_units: 0,
            spare_rights: 0,
        });
        StorageConfig {
            volume,
            ..storage_config(SLOTS)
        }
    };
    assert!(config(cmax).validate().is_ok());
    assert_eq!(
        config(cmax - 1).validate().err(),
        Some(ConfigError::RetiredUnitsBelowLargest {
            retired_units: cmax - 1,
            record_units: cmax,
        })
    );
}

#[test]
fn a_bound_of_the_largest_charge_and_spare_rights_below_the_objects_rights_validate_and_the_next_refuse()
 {
    let base = storage_config(SLOTS);
    let (cmax, rights) = (
        base.validate().unwrap().largest_geometry().total_units(),
        base.object_rights,
    );
    let config = |apart_units, read_units, spare_rights| {
        let mut volume = crate::storage::test_volume(UNITS * crate::storage::IO_UNIT, SLOTS);
        volume.maintenance = Some(VolumeWatermarks {
            low_units: 2,
            min_free_slots: 1,
            retired_units: cmax,
            apart_units,
            read_units,
            spare_rights,
        });
        StorageConfig {
            volume,
            ..storage_config(SLOTS)
        }
    };
    assert!(config(cmax, 0, rights - 1).validate().is_ok());
    assert!(config(cmax + 1, 1, 0).validate().is_ok());
    assert_eq!(
        config(cmax, 1, 0).validate().err(),
        Some(ConfigError::ReadUnitsAboveApart {
            read_units: 1,
            apart_units: cmax,
            record_units: cmax,
        })
    );
    assert_eq!(
        config(cmax - 1, 0, 0).validate().err(),
        Some(ConfigError::ApartUnitsBelowLargest {
            apart_units: cmax - 1,
            record_units: cmax,
        })
    );
    assert_eq!(
        config(cmax, 0, rights).validate().err(),
        Some(ConfigError::SpareRightsOutOfRange {
            spare_rights: rights,
            object_rights: rights,
        })
    );
}

/// A reservation like [`reserve_big`]'s, cancelled so it retires nothing.
pub(super) fn claim_big(storage: &Storage<TestPlatform>) -> Result<(), ReserveError> {
    storage
        .reserve(Some(4), Some(100), &mut generous())
        .map(|owner| owner.cancel().unwrap())
}

/// A storage whose headroom keeps two free units and one slot and whose
/// retired allowance is the largest object's charge.
fn allowance() -> Storage<TestPlatform> {
    let cmax = storage_config(SLOTS)
        .validate()
        .unwrap()
        .largest_geometry()
        .total_units();
    storage_with(Some(VolumeWatermarks {
        low_units: 2,
        min_free_slots: 1,
        retired_units: cmax,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    }))
}

/// The retired charge the domain counts, and the units every retired
/// slot's extents hold, counted from the records.
fn retired_census(storage: &Storage<TestPlatform>) -> (u64, u64) {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let counted = tables.domain.retired_units;
    let held = (0..SLOTS)
        .filter(|&slot| live.gate_state(slot).0 == super::tables::SlotState::Retired)
        .map(|slot| u64::from(tables.held_units(slot)))
        .sum();
    (counted, held)
}

/// Mandatory removal passes the allowance: invalidating every resident
/// retires them all, past `T`, while each claim refuses `RetiredPressure`
/// with nothing changed; funded maintenance returns the retired charge,
/// after which a claim succeeds. The retired census matches at every step.
#[test]
fn mass_invalidation_passes_the_allowance_and_funded_return_restores_claims() {
    let storage = allowance();
    let keys = fill_big(&storage);
    for &n in &keys {
        super::attempt_tests::invalidate(&storage, &key(n)).unwrap();
        let (counted, held) = retired_census(&storage);
        assert_eq!(counted, held, "the retired census");
    }
    let (retired, _) = retired_census(&storage);
    let limit = storage.domain_report().unwrap().retired_limit;
    assert!(
        retired > limit,
        "mandatory removal passes the allowance: {retired} of {limit}"
    );
    let before = storage.pool_report().unwrap().ledger;
    assert_eq!(
        before.unwrap().raw.free,
        RESERVE,
        "the clean reserve is short too"
    );
    assert_eq!(claim_big(&storage), Err(ReserveError::RetiredPressure));
    assert_eq!(storage.pool_report().unwrap().ledger, before);
    let mut calls = 0;
    while claim_big(&storage).is_err() {
        maintain(&storage);
        let (counted, held) = retired_census(&storage);
        assert_eq!(counted, held, "the retired census");
        calls += 1;
        assert!(calls < 100, "funded return never restored claims");
    }
    assert!(retired_census(&storage).0 < limit);
}

/// With only the largest unexpired objects and no blockers, headroom
/// eviction retires one victim within the allowance at a time, refuses
/// the next while it waits for return, and funded maintenance restores
/// capacity so a new object publishes and reads back by lookup.
#[test]
fn headroom_evicts_within_the_allowance_and_restores_capacity_for_a_new_object() {
    let storage = allowance();
    fill_big(&storage);
    let limit = storage.domain_report().unwrap().retired_limit;
    let mut calls = 0;
    while claim_big(&storage).is_err() {
        maintain(&storage);
        let (retired, held) = retired_census(&storage);
        assert_eq!(retired, held, "the retired census");
        assert!(retired <= limit, "eviction stays within the allowance");
        calls += 1;
        assert!(calls < 200, "headroom never restored capacity");
    }
    assert!(storage.maintain_totals().evicted >= 1);
    let fresh = 200;
    publish_big(&storage, fresh);
    let mut reader = storage.register().unwrap();
    assert!(lookup(&mut reader, &key(fresh), RETRIES).is_ok());
}

/// A body cap that makes `Cmax` exceed a one-unit object's charge.
const WIDE_BODY: usize = 3 * crate::storage::IO_UNIT;

fn one_retired_beside(wide: bool) -> (Storage<TestPlatform>, u64, usize, u64) {
    let cmax = StorageConfig {
        body_cap: WIDE_BODY,
        ..storage_config(SLOTS)
    }
    .validate()
    .unwrap()
    .largest_geometry()
    .total_units();
    let marks = VolumeWatermarks {
        low_units: crate::failover::records::FIRST_SLOT_UNIT + cmax,
        min_free_slots: 1,
        retired_units: cmax,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storage = storage_capped(UNITS, Some(marks), WIDE_BODY);
    publish_big(&storage, 1);
    let body = if wide {
        vec![2; WIDE_BODY]
    } else {
        vec![2; 100]
    };
    let victim = super::lookup_tests::publish(&storage, key(2), u64::MAX, &body).slot_index();
    super::attempt_tests::invalidate(&storage, &key(1)).unwrap();
    assert_eq!(retired_census(&storage), (1, 1));
    let units = {
        let mut access = storage.live_pool().unwrap().lock().unwrap();
        u64::from(access.tables().held_units(victim))
    };
    (storage, cmax, victim, units)
}

/// A victim's own charge decides its fit: with `T = Cmax` and one unit
/// retired, less than `Cmax` remains, and a one-unit victim still fits and
/// is committed, leaving the retired charge within `T`.
#[test]
fn a_victim_below_the_largest_charge_fits_beside_a_retired_charge_within_the_allowance() {
    let (storage, cmax, victim, units) = one_retired_beside(false);
    assert!(units < cmax, "the victim fits beside one retired unit");
    let report = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    assert!(!report.beyond_allowance);
    assert!(matches!(
        report.commit,
        Some(Commit::Evicted { victim: id, .. }) if id.slot_index() == victim
    ));
    assert_eq!(retired_census(&storage), (1 + units, 1 + units));
}

/// A victim of `Cmax` units beside one retired unit would take the retired
/// charge past `T = Cmax`, so the step refuses it and commits nothing.
#[test]
fn a_largest_victim_beside_one_retired_unit_is_refused() {
    let (storage, cmax, _, units) = one_retired_beside(true);
    assert_eq!(units, cmax, "the victim charges the largest object's units");
    let report = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    assert!(report.beyond_allowance);
    assert!(report.commit.is_none());
    assert_eq!(retired_census(&storage), (1, 1));
}

/// A retired object a lease still reads stays counted in the retired
/// charge after grace releases its anchor, until its extents return.
#[test]
fn a_reader_held_retired_object_keeps_its_charge_after_the_anchor_release() {
    let storage = allowance();
    let keys = fill_big(&storage);
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(keys[0]), RETRIES).unwrap();
    super::attempt_tests::invalidate(&storage, &key(keys[0])).unwrap();
    for _ in 0..4 {
        let _ = storage.certify(&mut generous()).unwrap();
        storage.service(&mut generous()).unwrap();
    }
    let (counted, held) = retired_census(&storage);
    assert_eq!(counted, held);
    assert!(counted >= 1, "the reader-held extent stays counted");
    assert_eq!(claim_big(&storage), Err(ReserveError::RetiredPressure));
    drop(lease);
    storage.service(&mut generous()).unwrap();
    assert_eq!(retired_census(&storage), (0, 0));
    assert_eq!(claim_big(&storage), Ok(()));
}

/// The planted control: the retired charge lowered by the units of a
/// projected return, as if a return still pending funded a claim. The
/// claim passes the pressure check, and the retired census rejects the
/// history.
#[test]
#[should_panic(expected = "the retired census")]
fn negative_control_a_projected_return_funding_a_claim_fails_the_census() {
    let storage = allowance();
    // Room for more claims beside one retired object at the allowance.
    publish_big(&storage, 1);
    super::attempt_tests::invalidate(&storage, &key(1)).unwrap();
    assert_eq!(claim_big(&storage), Err(ReserveError::RetiredPressure));
    {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        access.tables().domain.retired_units = 0;
    }
    assert_eq!(
        claim_big(&storage),
        Ok(()),
        "the planted charge funds the claim"
    );
    let (counted, held) = retired_census(&storage);
    assert_eq!(counted, held, "the retired census");
}

/// A replacement fill at the allowance refuses `RetiredPressure` before it
/// claims anything, and the incumbent stays current and readable.
#[test]
fn a_replacement_at_the_allowance_refuses_and_keeps_the_incumbent() {
    let storage = allowance();
    let keys = fill_big(&storage);
    super::attempt_tests::invalidate(&storage, &key(keys[0])).unwrap();
    let incumbent = keys[1];
    let mut reader = storage.register().unwrap();
    let before = lookup(&mut reader, &key(incumbent), RETRIES).unwrap().id();
    let ledger = storage.pool_report().unwrap().ledger;
    let refused = super::attempt_tests::begin(&storage, &key(incumbent))
        .unwrap()
        .reserve_storage(
            super::writable_tests::admit(&storage, 4, 100),
            Some(4),
            Some(100),
            super::publish_tests::TRIES,
            &mut generous(),
        )
        .err();
    assert_eq!(refused, Some(super::FillReserveError::RetiredPressure));
    assert_eq!(storage.pool_report().unwrap().ledger, ledger);
    assert_eq!(
        lookup(&mut reader, &key(incumbent), RETRIES).unwrap().id(),
        before
    );
}

#[test]
fn a_clean_report_leaves_only_stages_its_observations_name_as_skipped() {
    for case in ["healthy", "pool", "shard", "clock"] {
        let storage = ready(2);
        match case {
            "healthy" => {}
            "pool" => crate::storage::owner_fixture::poison_pool(&storage),
            "shard" => {
                fill_big(&storage);
                crate::storage::owner_fixture::poison_shard(&storage);
            }
            _ => storage.platform.ticks(&[None]),
        }
        let mut clean = 0;
        for _ in 0..50 {
            let Ok(Maintained::Open(report)) = storage.maintain(&mut WorkBudget::new(1 << 16))
            else {
                panic!("{case}: an open call");
            };
            if report.more_work {
                continue;
            }
            clean += 1;
            let done = [
                report.fills.done,
                report.certify.done,
                report.reclaim.done,
                report.expiry.done,
                report.headroom.done,
            ];
            let (expected, contended, clock) = match case {
                "healthy" => ([true; 5], 0, false),
                "pool" => ([true, true, false, true, false], 2, false),
                "shard" => ([true, true, true, true, false], 1, false),
                _ => ([true, true, true, false, true], 0, true),
            };
            assert_eq!(done, expected, "{case}: {report:?}");
            assert_eq!(report.contended, contended, "{case}: {report:?}");
            assert_eq!(report.clock_unavailable, clock, "{case}: {report:?}");
        }
        assert!(clean > 0, "{case}: a call reported no more work");
    }
}

/// The body of a three-extent object, the largest the run-wait fixtures admit.
const THREE: usize = 2 * EXTENT_PAYLOAD as usize + 1000;
/// Units of the run-wait fixtures' volume.
const RUN_UNITS: usize = 1024;
const RUN_CEILING: u64 = RUN_UNITS as u64 - RUN_UNITS as u64 % 63;
const RUN_SLOTS: usize = 160;
/// The reproducer's watermark: eight 16-unit holes beside the volume's free
/// tail cover a three-extent charge plus the clean reserve.
const FRAGMENTED_LOW: u64 = 144;

/// A publishable body whose record charges `units` units.
pub(super) fn resident(units: usize) -> Vec<u8> {
    vec![7; units * crate::storage::IO_UNIT - 300]
}

/// A storage of [`RUN_UNITS`] units and [`RUN_SLOTS`] slots admitting
/// three-extent objects, with watermarks `low_units` and `retired_units`.
fn run_storage(low_units: u64, retired_units: u64) -> Storage<TestPlatform> {
    storage_arena(
        RUN_UNITS,
        Some(VolumeWatermarks {
            low_units,
            min_free_slots: 1,
            retired_units,
            apart_units: u64::MAX,
            read_units: 0,
            spare_rights: 0,
        }),
        THREE,
        1,
        1,
        RUN_SLOTS,
    )
}

/// The charge of the largest object, a three-extent one, from a promise on
/// a storage of its own.
fn largest() -> u64 {
    let storage = run_storage(200, u64::MAX);
    let builder = storage
        .promise(Some(0), Some(THREE), &mut generous())
        .unwrap();
    builder.remaining()
}

fn fill_residents(storage: &Storage<TestPlatform>, sizes: &[usize]) -> Vec<(u8, u64)> {
    let mut residents = Vec::new();
    loop {
        let units = sizes[residents.len() % sizes.len()];
        if storage.domain_report().unwrap().claimable_units < units as u64 {
            return residents;
        }
        let n = residents.len() as u8 + 1;
        super::lookup_tests::publish(storage, key(n), u64::MAX, &resident(units));
        residents.push((n, units as u64));
    }
}

/// The fragmentation reproducer with a retired allowance of
/// `retired_units`: a full volume of 16-unit residents, the ones `visited`
/// selects read since their publication, then headroom until the free units
/// reach the watermark, whose SIEVE victims are unread residents first. A
/// victim may still be in flight.
fn fragmented_with(visited: impl Fn(u8) -> bool, retired_units: u64) -> Storage<TestPlatform> {
    let storage = run_storage(FRAGMENTED_LOW, retired_units);
    let keys = fill_residents(&storage, &[16]);
    let mut reader = storage.register().unwrap();
    for &(n, _) in keys.iter().filter(|&&(n, _)| visited(n)) {
        drop(lookup(&mut reader, &key(n), RETRIES).unwrap());
    }
    drop(reader);
    for _ in 0..4000 {
        if storage.domain_report().unwrap().free_units >= FRAGMENTED_LOW {
            return storage;
        }
        maintain(&storage);
    }
    panic!("headroom never freed the watermark's units");
}

/// [`fragmented_with`] under an unbounded retired allowance.
fn fragmented(visited: impl Fn(u8) -> bool) -> Storage<TestPlatform> {
    fragmented_with(visited, u64::MAX)
}

/// After a call evicts, at least one headroom measure must be strictly below
/// its target plus one victim's size.
fn within_one_victim(
    storage: &Storage<TestPlatform>,
    report: &MaintainReport,
    victim: u64,
) -> bool {
    let domain = storage.domain_report().unwrap();
    let free = domain.free_units.saturating_sub(domain.escrow_units);
    report.evicted == 0
        || free + domain.in_flight_units < domain.low_units + victim
        || domain.longest_run < domain.kept_run + victim
}

/// A waiting builder's refused extent sets `kept_run`.
#[test]
fn a_waiting_builder_feeds_the_kept_run_and_completes_through_headroom() {
    let storage = fragmented(|n| n % 2 == 0);
    let at = storage.domain_report().unwrap();
    assert_eq!(
        (at.free_units, at.low_units, at.longest_run, at.kept_run),
        (FRAGMENTED_LOW, FRAGMENTED_LOW, 16, 0),
        "the free units stand at the watermark in 16-unit holes between read residents: {at:?}"
    );
    assert_eq!(
        evicted_by(&storage, 20),
        0,
        "free units at the watermark evict nothing"
    );
    let mut builder = storage
        .promise(Some(0), Some(THREE), &mut generous())
        .unwrap();
    assert_eq!(
        builder.place(&mut generous()).err(),
        Some(super::PromiseError::Reserve(ReserveError::PayloadFull))
    );
    assert!(builder.waiting());
    assert_eq!(
        storage.domain_report().unwrap().kept_run,
        63,
        "the refused extent of 63 units is the kept run"
    );
    for _ in 0..4000 {
        let report = maintain(&storage);
        assert!(
            within_one_victim(&storage, &report, 16),
            "a victim past the watermark: {report:?}"
        );
        match builder.retry(&mut generous()) {
            Ok(true) => {
                assert!(builder.is_complete() && !builder.waiting());
                assert_eq!(storage.domain_report().unwrap().escrow_units, 0);
                builder.cancel();
                return;
            }
            Ok(false) | Err(super::PromiseError::Reserve(ReserveError::PayloadFull)) => {}
            Err(error) => panic!("placement refused: {error:?}"),
        }
    }
    panic!("headroom never completed the waiting builder");
}

/// With no resident read, or every resident read, headroom's victims at the
/// watermark are address neighbours, so a free run holds the object and its
/// placement completes without waiting.
#[test]
fn an_unread_or_fully_read_volume_places_the_object_without_waiting() {
    for visited in [false, true] {
        let storage = fragmented(|_| visited);
        assert!(
            storage.domain_report().unwrap().longest_run >= 64,
            "visited {visited}"
        );
        let mut builder = storage
            .promise(Some(0), Some(THREE), &mut generous())
            .unwrap();
        assert!(builder.place(&mut generous()).unwrap(), "visited {visited}");
        assert!(!builder.waiting(), "visited {visited}");
        builder.cancel();
    }
}

/// `reserve` returns `PayloadFull` for a 17-unit run while the reader pins returns.
#[test]
fn kept_run_eviction_stops_at_the_in_flight_credit_and_its_return_joins_the_run() {
    let storage = fragmented(|n| n % 2 == 0);
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    let seventeen = 17 * crate::storage::IO_UNIT - 2048;
    let refused = storage
        .reserve(Some(0), Some(seventeen), &mut generous())
        .map(drop);
    assert_eq!(refused, Err(ReserveError::PayloadFull));
    assert_eq!(
        evicted_by(&storage, 400),
        1,
        "one 16-unit victim in flight beside the longest run of 16 covers the kept run of 17"
    );
    let blocked = storage.domain_report().unwrap();
    assert_eq!(
        (
            blocked.kept_run,
            blocked.longest_run,
            blocked.in_flight_units,
            blocked.free_units
        ),
        (17, 16, 16, FRAGMENTED_LOW),
        "{blocked:?}"
    );
    drop(protected);
    drop(pinned);
    assert_eq!(
        evicted_by(&storage, 40),
        0,
        "the window's one victim is in flight"
    );
    let made = storage.domain_report().unwrap();
    assert_eq!(
        (made.longest_run, made.in_flight_units, made.free_units),
        (48, 0, FRAGMENTED_LOW + 16),
        "the victim held units 16 to 31 between the two lowest holes of 16 units, so its return joins them: \
         {made:?}"
    );
}

/// The promise reserves 127 of 144 free units in escrow, leaving 17 toward the watermark.
#[test]
fn an_escrow_counts_against_the_free_units_and_the_in_flight_units_cover_the_rest() {
    let storage = fragmented(|n| n % 2 == 0);
    let builder = storage
        .promise(Some(0), Some(THREE), &mut generous())
        .unwrap();
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    for _ in 0..400 {
        maintain(&storage);
    }
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (
            domain.free_units,
            domain.escrow_units,
            domain.in_flight_units,
            domain.kept_run
        ),
        (FRAGMENTED_LOW, 127, 128, 0),
        "the escrow of 127 leaves 17 of the 144 free units to count, and eight 16-unit victims in flight \
         bring them past the watermark of 144, which seven leave at 129: {domain:?}"
    );
    drop(protected);
    drop(pinned);
    builder.cancel();
}

/// With returns blocked and the retired allowance at the largest object's
/// charge, headroom on the fragmented reproducer stops once the next victim
/// would take the retired charge past it, short of the in-flight credit, and
/// the step names the refused victim as beyond the allowance.
#[test]
fn eviction_stops_at_the_retired_allowance() {
    let cmax = largest();
    // The allowance binds before the in-flight credit of the watermark.
    assert!(cmax < FRAGMENTED_LOW, "largest charge {cmax}");
    let storage = fragmented_with(|n| n % 2 == 0, cmax);
    let builder = storage
        .promise(Some(0), Some(THREE), &mut generous())
        .unwrap();
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    for _ in 0..400 {
        maintain(&storage);
    }
    let domain = storage.domain_report().unwrap();
    assert!(domain.retired_units <= cmax && domain.retired_units + 16 > cmax);
    assert!(
        domain.free_units - domain.escrow_units + domain.in_flight_units < domain.low_units,
        "the allowance stopped eviction first: {domain:?}"
    );
    let step = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    assert!(step.beyond_allowance && step.commit.is_none());
    // The refusal leaves the hand on the refused member, so the next step
    // refuses the same slot.
    let hand = || {
        storage
            .live_pool()
            .unwrap()
            .lock()
            .unwrap()
            .tables()
            .domain
            .hand
    };
    let refused = hand();
    let again = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    assert!(again.beyond_allowance && again.commit.is_none());
    assert_eq!(hand(), refused, "the hand stays on the refused slot");
    drop(protected);
    drop(pinned);
    builder.cancel();
}

/// When every resident of the fragmented reproducer is leased, headroom
/// evicts nothing and reports the readers-or-I/O block.
#[test]
fn eviction_stops_when_every_member_is_leased() {
    let storage = fragmented(|n| n % 2 == 0);
    let builder = storage
        .promise(Some(0), Some(THREE), &mut generous())
        .unwrap();
    let mut reader = storage.register().unwrap();
    let leases: Vec<_> = (1..=u8::MAX)
        .filter_map(|n| lookup(&mut reader, &key(n), RETRIES).ok())
        .collect();
    let evicted = storage.maintain_totals().evicted;
    let mut blocked = false;
    for _ in 0..40 {
        blocked |= maintain(&storage).blocked_by_readers_or_io;
    }
    assert_eq!(
        storage.maintain_totals().evicted,
        evicted,
        "every member is leased"
    );
    assert!(blocked, "the stop reports readers or I/O");
    drop(leases);
    builder.cancel();
}

#[test]
fn a_refused_claim_s_run_is_made_and_made_again_when_a_claim_takes_it() {
    let storage = storage_capped(UNITS, Some(watermarks(3, 1)), crate::storage::IO_UNIT + 1);
    fill_big(&storage);
    for n in [2, 4, 6] {
        super::attempt_tests::invalidate(&storage, &key(n)).unwrap();
    }
    let _ = storage.certify(&mut generous()).unwrap();
    storage.service(&mut generous()).unwrap();
    let read = || {
        let domain = storage.domain_report().unwrap();
        (domain.free_units, domain.longest_run, domain.kept_run)
    };
    assert_eq!(
        read(),
        (4, 1, 0),
        "units 1, 3, 5 and the reserve's unit 15 are free, each a run of one"
    );
    assert_eq!(
        evicted_by(&storage, 20),
        0,
        "four free units cover the watermark of 3"
    );
    let two_units = |storage| {
        Storage::reserve(
            storage,
            Some(4),
            Some(crate::storage::IO_UNIT + 1),
            &mut generous(),
        )
    };
    assert_eq!(
        two_units(&storage).map(drop),
        Err(ReserveError::PayloadFull),
        "three units are claimable and no run holds two"
    );
    assert_eq!(read(), (4, 1, 2), "the refused claim's two units are kept");
    assert_eq!(
        evicted_by(&storage, 20),
        1,
        "the oldest resident's unit 0 in flight beside a run of one covers the kept run"
    );
    assert_eq!(read(), (5, 2, 2), "unit 0 returned beside unit 1");
    let taken = two_units(&storage).expect("the kept run holds the claim");
    assert_eq!(read(), (3, 1, 2), "the claim took units 0 and 1");
    assert_eq!(
        evicted_by(&storage, 20),
        1,
        "three free units cover the watermark, and the kept run takes the resident of unit 2"
    );
    assert_eq!(read(), (4, 2, 2), "unit 2 returned beside unit 3");
    drop(taken);
}

/// Fills the empty `storage` with a 16-unit resident at the volume's start
/// and a held filler, then one-unit walls that cut the rest of the free
/// space into `holes` in address order; the last hole joins the clean
/// reserve's free unit at the volume's end. Returns the claims that stay
/// held.
fn walled<'s>(
    storage: &'s Storage<TestPlatform>,
    holes: &[u64],
) -> Vec<super::ExtentReservation<'s, TestPlatform>> {
    let payload = storage.domain_report().unwrap().free_units;
    let count = holes.len() as u64;
    let filler = payload - 16 - holes.iter().sum::<u64>() - count + 1;
    super::lookup_tests::publish(storage, key(1), u64::MAX, &resident(16));
    // Claims of at most 62 units, each one extent, that cover `units` units
    // in address order.
    let claim = |mut units: u64| {
        let mut claims = Vec::new();
        while units > 0 {
            let piece = units.min(62);
            let body = piece as usize * crate::storage::IO_UNIT - 2048;
            claims.push(
                storage
                    .reserve(Some(0), Some(body), &mut generous())
                    .unwrap(),
            );
            units -= piece;
        }
        claims
    };
    let mut held = claim(filler);
    let mut cut = Vec::new();
    for (index, &units) in holes.iter().enumerate() {
        if index + 1 == holes.len() {
            cut.extend(claim(units - 1));
        } else {
            cut.extend(claim(units));
            held.extend(claim(1));
        }
    }
    assert_eq!(storage.domain_report().unwrap().free_units, 1);
    for hole in cut {
        hole.cancel().unwrap();
    }
    let runs = super::boundary_tests::free_runs(storage);
    assert_eq!(
        runs.iter().map(|&(_, len)| len).collect::<Vec<_>>(),
        holes,
        "{runs:?}"
    );
    held
}

/// The victims `calls` maintenance calls evict.
pub(super) fn evicted_by(storage: &Storage<TestPlatform>, calls: usize) -> u64 {
    let before = storage.maintain_totals().evicted;
    for _ in 0..calls {
        maintain(storage);
    }
    storage.maintain_totals().evicted - before
}

#[test]
fn free_units_at_the_watermark_are_not_short_in_holes_of_any_length() {
    let n = (RUN_UNITS as u64 - 16 + 1) / 64;
    let low = 63 * n;
    let mut holes = vec![62, 64];
    holes.resize(n as usize, 63);
    let storage = run_storage(low, u64::MAX);
    let held = walled(&storage, &holes);
    let domain = storage.domain_report().unwrap();
    assert_eq!(domain.free_units, low, "{domain:?}");
    assert_eq!(
        domain.placeable_units + 63,
        low,
        "the 62-unit hole holds no 63-unit charge: {domain:?}"
    );
    assert_eq!(
        evicted_by(&storage, 20),
        0,
        "the free units cover the watermark"
    );
    drop(held);
}

/// Four 63-unit holes hold 252 free units, above a 128-unit watermark,
/// so twenty calls evict nothing. A three-extent promise escrows 127 units,
/// and the next call reads `252 - 127 < 128` and evicts. Placing the
/// builder lowers the placeable units by at most its charge plus one charge
/// less a unit. This layout reaches that bound: the two full extents take
/// two holes and the one-unit tail leaves a 62-unit hole that counts zero,
/// so one whole hole stays placeable.
#[test]
fn the_escrow_counts_against_free_units_and_a_placement_bounds_the_placeable_drop() {
    let storage = run_storage(128, u64::MAX);
    let held = walled(&storage, &[63; 4]);
    assert_eq!(storage.domain_report().unwrap().placeable_units, 252);
    assert_eq!(evicted_by(&storage, 20), 0, "252 free units cover 128");
    let mut builder = storage
        .promise(Some(0), Some(THREE), &mut generous())
        .unwrap();
    let charge = builder.remaining();
    assert_eq!(charge, 127);
    assert_eq!(
        evicted_by(&storage, 1),
        1,
        "the escrow leaves the volume short"
    );
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (domain.placeable_units, domain.in_flight_units),
        (252, 16),
        "the 16-unit victim is still in flight beside the four holes"
    );
    let before = domain.placeable_units;
    assert!(builder.place(&mut generous()).unwrap());
    let after = storage.domain_report().unwrap().placeable_units;
    assert_eq!(
        (before - after, after),
        (charge + 62, 63),
        "the tail leaves a 62-unit hole"
    );
    builder.cancel();
    drop(held);
}

/// The 63-unit charge leaves a 16-unit remainder in the 1,024-unit volume,
/// so a watermark at the 1,008-unit placeable ceiling holds residents within
/// that remainder.
#[test]
fn a_watermark_at_the_placeable_ceiling_keeps_residents_within_the_remainder() {
    assert_eq!(RUN_CEILING, 1008);
    let storage = run_storage(RUN_CEILING, u64::MAX);
    assert_eq!(
        storage.domain_report().unwrap().placeable_units,
        RUN_CEILING
    );
    super::lookup_tests::publish(&storage, key(1), u64::MAX, &resident(8));
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (domain.free_units, domain.placeable_units),
        (1016, RUN_CEILING)
    );
    assert_eq!(
        evicted_by(&storage, 20),
        0,
        "the ceiling covers the watermark"
    );
    super::lookup_tests::publish(&storage, key(2), u64::MAX, &resident(9));
    let domain = storage.domain_report().unwrap();
    assert_eq!((domain.free_units, domain.placeable_units), (1007, 945));
    assert_eq!(
        evicted_by(&storage, 1),
        1,
        "1,007 free units fall short of 1,008, and the first victim's eight units in flight cover the watermark"
    );
}

/// A storage whose headroom keeps `low_units` free units, one free slot and
/// a retired allowance of `retired_units`, full of one-unit residents behind
/// a two-unit one, and the keys of the one-unit residents.
pub(super) fn behind_wide(low_units: u64, retired_units: u64) -> (Storage<TestPlatform>, Vec<u8>) {
    let marks = VolumeWatermarks {
        low_units,
        min_free_slots: 1,
        retired_units,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storage = storage_capped(UNITS, Some(marks), crate::storage::IO_UNIT + 1);
    let wide = vec![0; crate::storage::IO_UNIT + 1];
    super::lookup_tests::publish(&storage, key(200), u64::MAX, &wide);
    let keys = fill_big(&storage);
    (storage, keys)
}

/// The totals after `calls` funded calls, each running its headroom stage,
/// with a reader pinned so every evicted extent stays in flight.
fn totals_pinned(storage: &Storage<TestPlatform>, calls: usize) -> super::MaintainTotals {
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    for _ in 0..calls {
        assert!(maintain(storage).headroom.ran);
    }
    drop(protected);
    storage.maintain_totals()
}

thread_local! {
    static COMMITS: std::cell::RefCell<Vec<Commit>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn record_commit(_: super::allocation::AllocationId, commit: Option<Commit>) {
    if let Some(commit) = commit {
        COMMITS.with(|commits| commits.borrow_mut().push(commit));
    }
}

/// Runs `f` and returns its result with every commit a removal step on this thread made while it ran, in order.
fn commits_during<T>(f: impl FnOnce() -> T) -> (T, Vec<Commit>) {
    COMMITS.with(|commits| commits.borrow_mut().clear());
    super::evict::OBSERVE_COMMIT.with(|cell| cell.set(Some(record_commit)));
    let result = f();
    super::evict::OBSERVE_COMMIT.with(|cell| cell.set(None));
    (result, COMMITS.with(|commits| commits.take()))
}

fn three_extents(storage: &Storage<TestPlatform>, id: super::allocation::AllocationId) -> u64 {
    super::sequence_tests::published_sequence(storage, id, 3)
        .extents
        .iter()
        .map(|extent| u64::from(extent.len_units()))
        .sum()
}

#[test]
fn a_sequence_victim_adds_every_extent_s_units() {
    let storage = run_storage(RUN_CEILING, u64::MAX);
    let id = super::lookup_tests::publish(&storage, key(1), u64::MAX, &[1; 100]);
    assert_eq!(three_extents(&storage, id), 127);
    let totals = totals_pinned(&storage, 1);
    assert_eq!(
        (totals.evicted, totals.short_stages, totals.evicted_units),
        (1, 1, 127)
    );
}

/// The 127-unit sequence victim exceeds the 126 units remaining in the allowance after the one-unit eviction.
#[test]
fn the_allowance_prices_a_sequence_victim_at_every_extent() {
    assert_eq!(largest(), 127, "a three-extent object charges 127 units");
    let storage = run_storage(RUN_CEILING, 127);
    super::lookup_tests::publish(&storage, key(1), u64::MAX, &[1; 100]);
    let id = super::lookup_tests::publish(&storage, key(2), u64::MAX, &[2; 100]);
    assert_eq!(three_extents(&storage, id), 127);
    let (totals, commits) = commits_during(|| totals_pinned(&storage, 2));
    assert!(
        matches!(commits[..], [Commit::Evicted { .. }]),
        "{commits:?}"
    );
    assert_eq!(
        (totals.evicted, totals.short_stages, totals.evicted_units),
        (1, 2, 1)
    );
}

/// A victim's units count in the evicting call even when its retirement parks behind a busy pool gate.
#[test]
fn a_parked_victim_s_units_count_in_the_evicting_call() {
    let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(behind_wide(4, u64::MAX).0));
    storage.maintain.stage.store(
        MaintainStage::Headroom as usize,
        std::sync::atomic::Ordering::Relaxed,
    );
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    let holder = super::evict_tests::hold_pool_gate_during_commit(storage);
    let report = open(storage.maintain(&mut WorkBudget::new(storage.maintain_minimum())));
    let counted = storage.maintain_totals();
    let pending = storage.live_pool().unwrap().pending_mark().is_pending();
    super::evict_tests::release_holder(holder);
    assert_eq!(
        (report.started_in, report.evicted),
        (MaintainStage::Headroom, 1),
        "{report:?}"
    );
    assert!(pending, "the retirement parked behind the held gate");
    assert_eq!(
        (counted.evicted, counted.short_stages, counted.evicted_units),
        (1, 1, 2)
    );
    maintain(storage);
    assert!(!storage.live_pool().unwrap().pending_mark().is_pending());
    let totals = storage.maintain_totals();
    assert_eq!(
        (totals.evicted, totals.short_stages, totals.evicted_units),
        (2, 2, 3),
        "the second stage takes the one-unit victim that the reserve's free unit and the first victim's two leave the four-unit watermark short of"
    );
    drop(protected);
}

/// A headroom stage that evicts counts one short stage and adds its victims'
/// own units: the first victim, the oldest resident, spans two units and the
/// second one unit, so the units total is 3, the victims' own units, above
/// the victim count, 2. The reserve has one free unit.
/// With it, the victims' three in-flight units meet the four-unit watermark, so
/// subsequent headroom stages leave the totals unchanged.
#[test]
fn an_evicting_headroom_stage_counts_a_short_stage_and_its_victim_s_units() {
    let (storage, _) = behind_wide(4, u64::MAX);
    let totals = totals_pinned(&storage, 12);
    assert_eq!(
        (totals.evicted, totals.short_stages, totals.evicted_units),
        (2, 1, 3)
    );
}

/// The grace reading counts the free units and the in-flight units. With a
/// pinned reader, each report reads unblocked while the reserve's one free unit and the wide victim's two
/// in-flight units fall short of the four-unit watermark. Once the
/// next victim brings the in-flight units to three, eviction stops, and a later call's
/// report reads blocked with no claimable unit.
#[test]
fn the_grace_reading_waits_for_in_flight_units_to_cover_the_low_unit_shortfall() {
    let (storage, _) = behind_wide(4, u64::MAX);
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    let mut blocked_at = None;
    let mut short_at_two = false;
    let minimum = storage.maintain_minimum();
    for call in 0..60 {
        let report = if call < 2 {
            storage.maintain.stage.store(
                MaintainStage::Headroom as usize,
                std::sync::atomic::Ordering::Relaxed,
            );
            let report = open(storage.maintain(&mut WorkBudget::new(minimum)));
            assert_eq!(
                report.evicted, 1,
                "the minimum funds one victim: {report:?}"
            );
            report
        } else {
            maintain(&storage)
        };
        let Some(domain) = report.domain else {
            continue;
        };
        assert_eq!((domain.free_units, domain.placeable_units), (1, 0));
        if report.blocked_by_readers_or_io {
            assert_eq!(domain.in_flight_units, 3, "{report:?}");
            blocked_at = Some(domain);
        } else if domain.in_flight_units == 2 && domain.claimable_units == 0 {
            short_at_two = true;
        }
    }
    assert!(short_at_two, "no unblocked read at two in-flight units");
    let domain = blocked_at.expect("a call read grace blocked");
    assert_eq!(domain.claimable_units, 0, "{domain:?}");
    assert_eq!(storage.maintain_totals().evicted, 2);
    drop(protected);
}

/// A victim invalidated between its selection and its commit ends `Absent`:
/// the stage read the volume short, so it counts, and the units total stays
/// at zero.
#[test]
fn an_absent_headroom_commit_counts_the_stage_and_no_units() {
    let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(behind_wide(3, u64::MAX).0));
    storage.maintain.stage.store(
        MaintainStage::Headroom as usize,
        std::sync::atomic::Ordering::Relaxed,
    );
    STORAGE.with(|cell| cell.set(Some(storage)));
    super::evict::INTERPOSE_BEFORE_COMMIT.with(|hook| {
        hook.set(Some(|| {
            let storage = STORAGE.with(Cell::get).unwrap();
            super::attempt_tests::invalidate(storage, &key(200)).unwrap();
        }))
    });
    let report = open(storage.maintain(&mut WorkBudget::new(storage.maintain_minimum())));
    assert!(
        super::evict::INTERPOSE_BEFORE_COMMIT
            .with(Cell::take)
            .is_none(),
        "the commit hook ran"
    );
    assert_eq!(report.started_in, MaintainStage::Headroom);
    assert_eq!(
        (report.evicted, report.contended, report.replacing),
        (0, 0, 0),
        "{report:?}"
    );
    let totals = storage.maintain_totals();
    assert_eq!(
        (totals.evicted, totals.short_stages, totals.evicted_units),
        (0, 1, 0)
    );
}

/// A stage that reads the volume short and commits zero victims counts the
/// short stage and adds no units: with every member leased, selection retains
/// every member and chooses none; with the shard gate poisoned every commit
/// refuses; with the retired allowance at the largest charge the first victim
/// fills it, adding its 2 units, and every later victim lies beyond it.
#[test]
fn a_short_stage_without_a_victim_counts_the_stage_and_no_units() {
    let calls = 6;
    let (leased, leased_commits) = {
        let (storage, keys) = behind_wide(3, u64::MAX);
        let mut reader = storage.register().unwrap();
        let leases: Vec<_> = [200]
            .iter()
            .chain(&keys)
            .map(|&n| lookup(&mut reader, &key(n), RETRIES).unwrap())
            .collect();
        let totals = commits_during(|| totals_pinned(&storage, calls));
        drop(leases);
        totals
    };
    assert!(leased_commits.is_empty(), "{leased_commits:?}");
    let (poisoned, poisoned_commits) = {
        let (storage, _) = behind_wide(3, u64::MAX);
        super::attempt_tests::gate(&storage)
            .try_lock()
            .unwrap()
            .poison();
        commits_during(|| totals_pinned(&storage, calls))
    };
    assert!(
        !poisoned_commits.is_empty() && poisoned_commits.iter().all(|&c| c == Commit::Poisoned),
        "{poisoned_commits:?}"
    );
    let cmax = StorageConfig {
        body_cap: crate::storage::IO_UNIT + 1,
        ..storage_config(SLOTS)
    }
    .validate()
    .unwrap()
    .largest_geometry()
    .total_units();
    assert_eq!(cmax, 2, "the two-unit resident is the largest charge");
    let (beyond, beyond_commits) = commits_during(|| totals_pinned(&behind_wide(8, cmax).0, calls));
    assert!(
        matches!(beyond_commits[..], [Commit::Evicted { .. }]),
        "{beyond_commits:?}"
    );
    for (name, totals, evicted) in [
        ("leased", leased, (0, 0)),
        ("poisoned", poisoned, (0, 0)),
        ("beyond the allowance", beyond, (1, 2)),
    ] {
        assert_eq!(
            (totals.evicted, totals.evicted_units),
            evicted,
            "{name}: {totals:?}"
        );
        assert_eq!(totals.short_stages, calls as u64, "{name}: {totals:?}");
    }
}

/// A headroom stage that finds the pool gate busy returns before the
/// selection hold reads the domain, so both totals stay at zero until a stage
/// takes the gate.
#[test]
fn a_busy_pool_gate_adds_to_neither_total() {
    let storage = ready(2);
    fill_big(&storage);
    let live = storage.live_pool().unwrap();
    let guard = live.try_lock().unwrap();
    let report = maintain(&storage);
    drop(guard);
    assert!(report.headroom.ran && report.domain.is_none(), "{report:?}");
    let totals = storage.maintain_totals();
    assert_eq!((totals.short_stages, totals.evicted_units), (0, 0));
    maintain(&storage);
    assert_eq!(storage.maintain_totals().short_stages, 1);
}

/// On the fragmentation reproducer the free units sit in 16-unit holes, so
/// every hole is shorter than a 63-unit charge and the placeable units are
/// zero; with
/// every resident unread or read, the free units hold full extents beside a
/// remainder. In every case the domain report's count equals the sum of each
/// free run's whole charges over the allocator's runs, below the free units.
#[test]
fn placeable_units_count_each_hole_s_whole_extents() {
    let alternate: fn(u8) -> bool = |n| n.is_multiple_of(2);
    for (visited, fragments) in [(alternate, true), (|_| false, false), (|_| true, false)] {
        let storage = fragmented(visited);
        let holes = super::boundary_tests::free_runs(&storage);
        let domain = storage.domain_report().unwrap();
        assert_eq!(
            domain.placeable_units,
            holes.iter().map(|&(_, len)| len / 63 * 63).sum::<u64>(),
            "{holes:?}"
        );
        assert_eq!(
            domain.free_units,
            holes.iter().map(|&(_, len)| len).sum::<u64>()
        );
        assert!(domain.placeable_units < domain.free_units, "{domain:?}");
        assert_eq!(domain.placeable_units == 0, fragments, "{domain:?}");
    }
}

/// A storage whose largest object is one one-unit extent charges one unit
/// per full extent, so every free unit is placeable: one published object
/// leaves a 15-unit run, and the report counts all 15 units placeable.
#[test]
fn a_one_extent_largest_object_makes_every_free_unit_placeable() {
    let storage = ready(2);
    publish_big(&storage, 1);
    let live = storage.domain_report().unwrap();
    assert_eq!((live.placeable_units, live.free_units), (15, 15));
}

#[test]
fn a_two_unit_largest_object_counts_whole_two_unit_charges() {
    let storage = storage_capped(UNITS, Some(watermarks(3, 1)), crate::storage::IO_UNIT + 1);
    publish_big(&storage, 1);
    let domain = storage.domain_report().unwrap();
    assert_eq!((domain.placeable_units, domain.free_units), (14, 15));
}

/// `domain_report` returns `None` once the owner leaves the `Live` phase, as
/// after finalization drains it.
#[test]
fn a_finalized_storage_reports_no_domain() {
    let mut storage = ready(2);
    assert!(storage.domain_report().is_some());
    storage.close();
    drain_closed(&storage);
    assert_eq!(
        super::test_platform::finalize(&mut storage),
        Ok(Finalization::Drained)
    );
    assert_eq!(storage.domain_report(), None);
}

/// `domain_report` holds the pool gate while it reads the domain, so a
/// read that panics poisons the gate (storage/gate.rs module doc: "A holder
/// that panics poisons the gate on release"). A root whose level count is
/// zero makes the longest-run read panic. The report runs on a thread that
/// is not unwinding and from a destructor that catches the panic while its
/// thread unwinds from another; a guard taken during the unwind would
/// release open on drop.
#[test]
fn a_panicking_domain_read_poisons_the_pool_gate_even_during_unwinding() {
    use crate::storage::gate::GateError;
    struct ReportsOnDrop<'a> {
        storage: &'a Storage<TestPlatform>,
        panicked: &'a Cell<bool>,
    }
    impl Drop for ReportsOnDrop<'_> {
        fn drop(&mut self) {
            let storage = self.storage;
            let reported =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| storage.domain_report()));
            self.panicked.set(reported.is_err());
        }
    }
    for unwinding in [false, true] {
        let storage = storage_with(Some(watermarks(2, 1)));
        let live = storage.live_pool().unwrap();
        {
            let mut access = live.lock().unwrap();
            access.tables().extents().plant_levels(0);
            access.release();
        }
        let panicked = Cell::new(false);
        let reporter = ReportsOnDrop {
            storage: &storage,
            panicked: &panicked,
        };
        if unwinding {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                let _reporter = reporter;
                panic!("an unrelated panic with a live reporter");
            }));
            assert!(outcome.is_err());
        } else {
            drop(reporter);
        }
        assert!(
            panicked.get(),
            "premise: the domain read panicked, unwinding={unwinding}"
        );
        let poisoned = matches!(live.try_lock_quiet(), Err(GateError::Poisoned));
        // The planted root is malformed whatever the verdict; the storage's
        // own teardown must not read it.
        std::mem::forget(storage);
        assert!(
            poisoned,
            "the domain read's panic poisons the pool gate, unwinding={unwinding}"
        );
    }
}

/// The sink receives the expired member first, then the headroom victims
/// for keys 2 and 3 in that order, each with the fingerprint its key routes
/// to and the allocation it was published under.
#[test]
fn every_removed_member_has_exact_fingerprint_and_incarnation_in_stage_order() {
    let storage = ready(4);
    let expired = super::lookup_tests::publish(&storage, key(1), 2_000_000, &[1; 100]);
    let victims =
        [2, 3].map(|n| super::lookup_tests::publish(&storage, key(n), u64::MAX, &[n; 100]));
    for n in 4..=15 {
        publish_big(&storage, n);
    }
    let fingerprint = |n| storage.route(&key(n)).unwrap().fingerprint();
    storage.platform.ticks(&[Some(3_000_000)]);
    storage.maintain.stage.store(
        MaintainStage::Expiry as usize,
        std::sync::atomic::Ordering::Relaxed,
    );
    let (mut seen, mut count) = ([None; 4], 0);
    let mut removed = [(0, 0); 2];
    let before = crate::instrument::allocations();
    for removed in &mut removed {
        let mut report = MaintainReport::default();
        let maintained = storage.maintain_into(&mut generous(), &mut report, |member| {
            seen[count] = Some(member);
            count += 1;
        });
        assert_eq!(maintained, Ok(None));
        *removed = (report.expired, report.evicted);
    }
    assert_eq!(crate::instrument::allocations(), before);
    assert_eq!(
        removed,
        [(1, 2), (0, 0)],
        "three units short of low_units = 4, under half of the mark, the expired member and two victims cover the shortfall in the first call"
    );
    assert_eq!(
        seen,
        [
            Some(super::RemovedMember {
                fingerprint: fingerprint(1),
                allocation: expired
            }),
            Some(super::RemovedMember {
                fingerprint: fingerprint(2),
                allocation: victims[0]
            }),
            Some(super::RemovedMember {
                fingerprint: fingerprint(3),
                allocation: victims[1]
            }),
            None,
        ]
    );
    let mut reader = storage.register().unwrap();
    for n in [1, 2, 3] {
        assert!(matches!(
            lookup(&mut reader, &key(n), RETRIES),
            Err(super::LookupError::Missing)
        ));
    }
    for n in 4..=15 {
        assert!(lookup(&mut reader, &key(n), RETRIES).is_ok());
    }
}

#[test]
fn maintenance_reports_the_exact_successor_after_reclaim_and_slot_reuse() {
    let mut config = storage_config(3);
    config.volume.maintenance = Some(watermarks(2, 1));
    let limits = [3];
    let storage = super::publish_tests::storage_from(
        &config,
        &index_config(&limits, (1, 1), 1),
        TestPlatform::heap(PAGE),
    );
    storage.platform.ticks(&[Some(1)]);
    let old = super::lookup_tests::publish(&storage, key(1), u64::MAX, &[1; 100]);
    let survivor = super::lookup_tests::publish(&storage, key(2), u64::MAX, &[2; 100]);
    let filler = super::lookup_tests::publish(&storage, key(3), u64::MAX, &[4; 100]);
    let returned = |n: u8, slot: usize| {
        storage
            .invalidate(&key(n), RETRIES, &mut generous())
            .unwrap();
        let state = || {
            let word = storage.live_pool().unwrap().records()[slot]
                .ident
                .load(std::sync::atomic::Ordering::Relaxed);
            super::word::state(word)
        };
        for _ in 0..8 {
            let _ = storage.certify(&mut generous()).unwrap();
            storage.service(&mut generous()).unwrap();
            if state() == super::SlotState::Free {
                break;
            }
        }
        assert_eq!(state(), super::SlotState::Free);
    };
    returned(1, old.slot_index());
    let successor = super::lookup_tests::publish(&storage, key(1), u64::MAX, &[3; 100]);
    assert_eq!(successor.slot_index(), old.slot_index());
    assert!(successor.incarnation() > old.incarnation());
    assert!(successor.incarnation() > 1);
    returned(3, filler.slot_index());
    super::lookup_tests::publish(&storage, key(3), u64::MAX, &[4; 100]);
    let fingerprint = storage.route(&key(1)).unwrap().fingerprint();
    let mut reader = storage.register().unwrap();
    let retained = lookup(&mut reader, &key(2), RETRIES).unwrap();
    assert_eq!(retained.id(), survivor);
    storage.maintain.stage.store(
        MaintainStage::Headroom as usize,
        std::sync::atomic::Ordering::Relaxed,
    );
    let mut seen = Vec::with_capacity(2);
    let mut report = MaintainReport::default();
    let before = crate::instrument::allocations();
    let maintained =
        storage.maintain_into(&mut generous(), &mut report, |member| seen.push(member));
    assert_eq!(crate::instrument::allocations(), before);
    assert_eq!(maintained, Ok(None));
    assert_eq!(report.started_in, MaintainStage::Headroom);
    assert_eq!((report.evicted, report.expired), (1, 0));
    assert_eq!(report.held, 1);
    assert_eq!(
        seen,
        [super::RemovedMember {
            fingerprint,
            allocation: successor
        }]
    );
    assert!(matches!(
        lookup(&mut reader, &key(1), RETRIES),
        Err(super::LookupError::Missing)
    ));
    assert_eq!(
        lookup(&mut reader, &key(2), RETRIES).unwrap().id(),
        survivor
    );
    drop(retained);
}

struct Burst {
    storage: Storage<TestPlatform>,
    residents: u32,
    published: Cell<u32>,
}

fn burst_key(n: u32) -> [u8; 32] {
    let mut name = [0x6b; 32];
    name[..4].copy_from_slice(&n.to_le_bytes());
    name
}

impl Burst {
    fn at_rest(residents: u32, min_free_slots: usize, premise_call: bool) -> Self {
        let slots = residents as usize + min_free_slots;
        let marks = watermarks(2, min_free_slots);
        let storage = storage_arena(2 * slots + 2, Some(marks), 200, 1, 0, slots);
        storage.platform.ticks(&[Some(1)]);
        for n in 0..residents {
            super::lookup_tests::publish(&storage, burst_key(n), u64::MAX, &[1; 100]);
        }
        let burst = Self {
            storage,
            residents,
            published: Cell::new(residents),
        };
        if premise_call {
            let rest = maintain(&burst.storage);
            assert_eq!(
                (rest.evicted, rest.domain.map(|domain| domain.free_slots)),
                (0, Some(min_free_slots)),
                "premise: the free slots meet the watermark and the call evicts nothing: {rest:?}"
            );
        }
        burst
    }

    fn found(&self, n: u32) -> bool {
        let mut reader = self.storage.register().unwrap();
        lookup(&mut reader, &burst_key(n), RETRIES).is_ok()
    }

    fn publish(&self, fills: usize) -> std::ops::Range<u32> {
        let claims: Vec<_> = (0..fills)
            .map(|_| {
                self.storage
                    .reserve(Some(4), Some(100), &mut generous())
                    .expect("premise: a free slot for each fill in flight")
            })
            .collect();
        let first = self.published.get();
        for mut claim in claims {
            claim.mark_written();
            let completed =
                claim.complete(burst_key(self.published.get()), u64::MAX, &mut generous());
            completed
                .ok()
                .unwrap()
                .publish(RETRIES, &mut generous())
                .unwrap();
            self.published.set(self.published.get() + 1);
        }
        first..self.published.get()
    }

    fn call(&self, budget: &mut WorkBudget) -> (MaintainReport, Vec<u32>) {
        let mut report = MaintainReport::default();
        let mut removed = Vec::new();
        let maintained = self.storage.maintain_into(budget, &mut report, |member| {
            let n = (0..self.published.get()).find(|&n| {
                self.storage.route(&burst_key(n)).unwrap().fingerprint() == member.fingerprint
            });
            removed.push(n.expect("a removed member holds a published key"));
        });
        assert_eq!(maintained, Ok(None));
        (report, removed)
    }
}

#[test]
fn four_objects_published_ahead_of_one_call_stay_and_the_call_takes_four_older_members() {
    for call_behind_each in [true, false] {
        let burst = Burst::at_rest(8, 4, true);
        (0..8).for_each(|n| assert!(burst.found(n)));
        let mut removed = Vec::new();
        if call_behind_each {
            for _ in 0..4 {
                burst.publish(1);
                removed.extend(burst.call(&mut generous()).1);
            }
        } else {
            burst.publish(4);
            removed.extend(burst.call(&mut generous()).1);
        }
        let found: Vec<bool> = (8..12).map(|n| burst.found(n)).collect();
        assert_eq!(
            (removed, found),
            (vec![0, 1, 2, 3], vec![true; 4]),
            "a call behind each publication: {call_behind_each}. The hand clears the bit of each member \
             read, keeps the four objects bound since the watermarks were last met and takes four \
             older members"
        );
    }
}

#[test]
fn the_hand_keeps_at_most_min_free_slots_members_at_the_head() {
    let burst = Burst::at_rest(2, 2, false);
    let mut reader = burst.storage.register().unwrap();
    let lease = lookup(&mut reader, &burst_key(0), RETRIES).unwrap();
    burst.publish(2);
    let (report, removed) = burst.call(&mut generous());
    assert_eq!(
        (removed, report.blocked_by_readers_or_io),
        (vec![1], true),
        "four objects were bound and no call read the watermarks as met. Under a watermark of two \
         slots the hand keeps the two newest, so it takes the unleased older member, and the leased \
         one blocks the second victim: {report:?}"
    );
    assert_eq!([2, 3].map(|n| burst.found(n)), [true; 2]);
    drop(lease);
}

#[test]
fn a_volume_whose_older_members_are_leased_stays_short_and_refuses_a_claim_until_a_lease_ends() {
    let burst = Burst::at_rest(2, 2, true);
    let mut reader = burst.storage.register().unwrap();
    let mut leases: Vec<_> = [0, 1]
        .map(|n| lookup(&mut reader, &burst_key(n), RETRIES).unwrap())
        .into();
    burst.publish(2);
    for call in 0..8 {
        let (report, removed) = burst.call(&mut generous());
        let short = report.domain.is_some_and(|domain| domain.short());
        assert_eq!(
            (removed, short, report.blocked_by_readers_or_io),
            (vec![], true, true),
            "call {call}: the two older members are leased and the two new ones are kept, so the stage \
             reads the volume short, takes none and names the readers: {report:?}"
        );
        assert_eq!(
            report.headroom.visited, 3,
            "call {call}: the hand passes the two leased members and returns to the tail at the older kept one: {report:?}"
        );
    }
    let claim = burst.storage.reserve(Some(4), Some(100), &mut generous());
    assert_eq!(
        claim.err(),
        Some(ReserveError::ObjectSlotsFull),
        "a claim behind the short reading finds no free slot"
    );
    drop(leases.pop());
    let (report, removed) = burst.call(&mut generous());
    assert_eq!(
        removed,
        vec![1],
        "the lease's end leaves an older member to the hand: {report:?}"
    );
    assert_eq!([2, 3].map(|n| burst.found(n)), [true; 2]);
    drop(leases);
}

#[test]
fn a_volume_with_one_older_member_takes_it_and_then_the_oldest_of_the_new_members() {
    let burst = Burst::at_rest(1, 4, true);
    burst.publish(4);
    let (report, removed) = burst.call(&mut generous());
    let found: Vec<bool> = (1..5).map(|n| burst.found(n)).collect();
    assert_eq!(
        (removed, found),
        (vec![0, 1, 2, 3], vec![false, false, false, true]),
        "five slots under a watermark of four hold one object at rest. The hand keeps one member fewer \
         than the domain holds, so the call takes the older member, then the oldest new member in each \
         step, and the newest stays: {report:?}"
    );
    let rest = burst.call(&mut generous()).0;
    assert!(
        rest.domain.is_some_and(|domain| !domain.short()),
        "the next call reads the watermarks as met: {rest:?}"
    );
}

fn flood_of_four(read_again: bool, least: bool) -> (u32, u64) {
    const ROUNDS: u32 = 32;
    let burst = Burst::at_rest(64, 64, true);
    let mut lost = 0;
    for round in 0..ROUNDS {
        let new = burst.publish(4);
        let mut calls = 0;
        loop {
            let mut budget = match least {
                true => WorkBudget::new(burst.storage.maintain_minimum()),
                false => WorkBudget::new(1 << 12),
            };
            let report = burst.call(&mut budget).0;
            calls += 1;
            if report.domain.is_some_and(|domain| !domain.short()) {
                break;
            }
            assert!(
                calls < 1 << 20,
                "round {round}: {calls} calls left the volume short: {report:?}"
            );
        }
        lost += new.clone().filter(|&n| !burst.found(n)).count() as u32;
        if read_again {
            (0..new.start).for_each(|n| {
                burst.found(n);
            });
        }
    }
    assert_eq!(burst.published.get(), burst.residents + 4 * ROUNDS);
    (lost, burst.storage.maintain_totals().evicted)
}

#[test]
fn a_flood_of_four_fills_a_round_under_a_watermark_of_sixty_four_slots_loses_no_object() {
    for read_again in [true, false] {
        for least in [false, true] {
            assert_eq!(
                flood_of_four(read_again, least),
                (0, 128),
                "read again: {read_again}, the least budget: {least}. Each of 32 rounds publishes four \
                 fills ahead of its maintenance calls, and those calls take four older members"
            );
        }
    }
}

/// `maintain_into` writes its caller's report on an open call alone. Over
/// identical histories that evict, the reports it writes equal the ones
/// `maintain` returns, and `maintain_into` invokes the sink
/// `evicted + expired` times per call. A call refused `BudgetExhausted` or
/// `NotConfigured` and a call on closed storage leave the caller's report
/// unchanged.
#[test]
fn maintain_into_writes_the_callers_report_on_an_open_call_alone() {
    let history = |in_place: bool| {
        let mut storage = ready(2);
        storage.install_hasher(crate::index::KeyHasher::with_key_pair(
            0x5eed_0001,
            0x5eed_0002,
        ));
        fill_big(&storage);
        (0..12)
            .map(|_| {
                if !in_place {
                    return maintain(&storage);
                }
                let mut report = MaintainReport::default();
                let mut removals = 0;
                assert_eq!(
                    storage.maintain_into(&mut generous(), &mut report, |_| removals += 1),
                    Ok(None)
                );
                assert_eq!(removals, report.evicted + report.expired, "{report:?}");
                report
            })
            .collect::<Vec<_>>()
    };
    let (by_value, in_place) = (history(false), history(true));
    assert!(by_value.iter().any(|report| report.evicted > 0));
    assert_eq!(by_value, in_place);

    let storage = ready(2);
    let mut report = MaintainReport::default();
    let mut removals = 0;
    assert_eq!(
        storage.maintain_into(&mut WorkBudget::new(0), &mut report, |_| removals += 1),
        Err(MaintainError::BudgetExhausted)
    );
    assert_eq!(report, MaintainReport::default());
    assert_eq!(
        storage_with(None).maintain_into(&mut generous(), &mut report, |_| removals += 1),
        Err(MaintainError::NotConfigured)
    );
    assert_eq!(report, MaintainReport::default());
    storage.close();
    assert!(matches!(
        storage.maintain_into(&mut generous(), &mut report, |_| removals += 1),
        Ok(Some(_))
    ));
    assert_eq!((report, removals), (MaintainReport::default(), 0));
}

#[test]
fn an_expired_resident_stands_while_the_volume_has_room_and_leaves_ahead_of_the_living_once_it_is_short()
 {
    const SECOND: u64 = 1_000_000_000;
    let storage = ready(2);
    super::lookup_tests::publish(&storage, key(1), 10 * SECOND, &[1; 100]);
    publish_big(&storage, 2);
    storage.platform.ticks(&[Some(10 * SECOND)]);
    for call in 0.. {
        let report = maintain(&storage);
        assert_eq!((report.expired, report.evicted), (0, 0), "{report:?}");
        if !report.more_work {
            break;
        }
        assert!(call < 50, "more_work never cleared");
    }
    assert_eq!(storage.maintain_totals().expired, 0);
    assert_eq!(storage.expired_in_place(), Some(1));
    assert_eq!(storage.domain_report().unwrap().members, 2);
    let mut reader = storage.register().unwrap();
    assert_eq!(
        lookup(&mut reader, &key(1), RETRIES).err(),
        Some(super::LookupError::Expired)
    );
    let mut living = vec![2u8];
    while storage.pool_report().unwrap().ledger.unwrap().raw.free != RESERVE {
        let n = living.len() as u8 + 2;
        publish_big(&storage, n);
        living.push(n);
    }
    let report = maintain(&storage);
    assert_eq!((report.expired, report.evicted), (1, 0), "{report:?}");
    assert_eq!(storage.expired_in_place(), Some(0));
    for n in living {
        drop(lookup(&mut reader, &key(n), RETRIES).unwrap());
    }
}

#[test]
fn a_fill_refused_for_its_index_has_the_sweep_take_the_expired_resident_of_a_volume_with_room() {
    use super::publication_tests::reserved;
    use super::writable::FillReserveError;
    const SECOND: u64 = 1_000_000_000;
    let fills = [2usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&[1], (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume(UNITS * crate::storage::IO_UNIT, SLOTS);
    volume.maintenance = Some(watermarks(2, 1));
    let config = StorageConfig {
        lease_limit: 64,
        volume,
        ..storage_config(SLOTS)
    };
    let validated = config.validate().unwrap();
    let index = index.validate(&validated).unwrap();
    let placement = PlacementConfig { control_home: 0 };
    let storage =
        Storage::initialize_indexed(&validated, index, &placement, TestPlatform::heap(PAGE))
            .unwrap();
    storage.platform.ticks(&[Some(1)]);
    super::lookup_tests::publish(&storage, key(1), 10 * SECOND, &[1; 100]);
    storage.platform.ticks(&[Some(10 * SECOND)]);
    for call in 0.. {
        if !maintain(&storage).more_work {
            break;
        }
        assert!(call < 50, "more_work never cleared");
    }
    assert_eq!(storage.expired_in_place(), Some(1));
    assert_eq!(
        reserved(&storage, &key(2), &[2; 20]).err(),
        Some(FillReserveError::IndexFull)
    );
    let mut expired = 0;
    for _ in 0..4 {
        expired += maintain(&storage).expired;
    }
    assert_eq!(expired, 1);
    assert_eq!(storage.expired_in_place(), Some(0));
    assert!(reserved(&storage, &key(2), &[2; 20]).is_ok());
}

fn settle(storage: &Storage<TestPlatform>) -> (usize, usize) {
    let (mut expired, mut evicted) = (0, 0);
    for _ in 0..50 {
        let report = maintain(storage);
        expired += report.expired;
        evicted += report.evicted;
        if !report.more_work {
            return (expired, evicted);
        }
    }
    panic!("more_work never cleared");
}

#[test]
fn a_volume_two_units_short_loses_its_two_expired_residents_and_no_living_one() {
    const SECOND: u64 = 1_000_000_000;
    let storage = ready(3);
    publish_big(&storage, 1);
    for n in [2, 3] {
        super::lookup_tests::publish(&storage, key(n), 10 * SECOND, &[n; 100]);
    }
    for n in 4..=15 {
        publish_big(&storage, n);
    }
    assert_eq!(
        storage.pool_report().unwrap().ledger.unwrap().raw.free,
        RESERVE
    );
    storage.platform.ticks(&[Some(10 * SECOND)]);
    let first = maintain(&storage);
    assert_eq!((first.expired, first.evicted), (2, 0), "{first:?}");
    assert!(first.more_work, "{first:?}");
    assert_eq!(settle(&storage), (0, 0));
    assert_eq!(storage.expired_in_place(), Some(0));
    let mut reader = storage.register().unwrap();
    for n in (1..=15).filter(|n| ![2, 3].contains(n)) {
        drop(lookup(&mut reader, &key(n), RETRIES).unwrap());
    }
}

#[test]
fn a_two_unit_publication_beside_one_unit_expired_residents_evicts_no_living_one() {
    const SECOND: u64 = 1_000_000_000;
    const UNIT: usize = crate::storage::IO_UNIT;
    let storage = storage_capped(UNITS, Some(watermarks(5, 1)), UNIT + 1);
    publish_big(&storage, 1);
    for n in 2..=5 {
        super::lookup_tests::publish(&storage, key(n), 10 * SECOND, &[n; 100]);
    }
    let free = || storage.pool_report().unwrap().ledger.unwrap().raw.free;
    let mut living = vec![1u8];
    while free() != RESERVE + 2 * UNIT {
        let n = living.len() as u8 + 5;
        publish_big(&storage, n);
        living.push(n);
    }
    super::lookup_tests::publish(&storage, key(200), u64::MAX, &vec![0; UNIT + 1]);
    living.push(200);
    assert_eq!(free(), RESERVE);
    storage.platform.ticks(&[Some(10 * SECOND)]);
    let first = maintain(&storage);
    assert_eq!((first.expired, first.evicted), (4, 0), "{first:?}");
    assert_eq!(settle(&storage), (0, 0));
    assert!(!storage.domain_report().unwrap().short());
    let mut reader = storage.register().unwrap();
    for n in living {
        drop(lookup(&mut reader, &key(n), RETRIES).unwrap());
    }
}

#[test]
fn an_index_ask_ends_at_its_first_removal_and_the_next_refusal_asks_again() {
    use super::publication_tests::reserved;
    use super::writable::FillReserveError;
    const SECOND: u64 = 1_000_000_000;
    let fills = [2usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&[2], (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume(UNITS * crate::storage::IO_UNIT, SLOTS);
    volume.maintenance = Some(watermarks(2, 1));
    let config = StorageConfig {
        lease_limit: 64,
        volume,
        ..storage_config(SLOTS)
    };
    let validated = config.validate().unwrap();
    let index = index.validate(&validated).unwrap();
    let placement = PlacementConfig { control_home: 0 };
    let storage =
        Storage::initialize_indexed(&validated, index, &placement, TestPlatform::heap(PAGE))
            .unwrap();
    storage.platform.ticks(&[Some(1)]);
    for n in [1, 2] {
        super::lookup_tests::publish(&storage, key(n), 10 * SECOND, &[n; 100]);
    }
    storage.platform.ticks(&[Some(10 * SECOND)]);
    assert_eq!(settle(&storage), (0, 0));
    for (n, standing) in [(3, 1), (4, 0)] {
        assert_eq!(
            reserved(&storage, &key(n), &[n; 20]).err(),
            Some(FillReserveError::IndexFull)
        );
        assert_eq!(settle(&storage), (1, 0), "key {n}");
        assert_eq!(storage.expired_in_place(), Some(standing), "key {n}");
        super::lookup_tests::publish(&storage, key(n), u64::MAX, &[n; 100]);
    }
}

#[test]
fn a_call_whose_allowance_ends_behind_its_expiry_leaves_headroom_deferred() {
    const SECOND: u64 = 1_000_000_000;
    let short_by_two = || {
        let storage = ready(4);
        publish_big(&storage, 1);
        for n in [2, 3] {
            super::lookup_tests::publish(&storage, key(n), 10 * SECOND, &[n; 100]);
        }
        for n in 4..=14 {
            publish_big(&storage, n);
        }
        storage.platform.ticks(&[Some(10 * SECOND)]);
        storage.maintain.stage.store(
            MaintainStage::Expiry as usize,
            std::sync::atomic::Ordering::Relaxed,
        );
        storage
    };
    let minimum = short_by_two().maintain_minimum();
    let stopped = (minimum..minimum + 64).find_map(|allowance| {
        let storage = short_by_two();
        let mut budget = WorkBudget::new(allowance);
        let report = open(storage.maintain(&mut budget));
        (report.expired == 1).then(|| (storage, report, budget.remaining()))
    });
    let (storage, first, left) =
        stopped.expect("an allowance whose sweep reaches an expired resident");
    let headroom = storage.stage_minima()[MaintainStage::Headroom as usize];
    assert!(
        left < headroom,
        "{left} steps left of {headroom}: {first:?}"
    );
    let domain = first
        .domain
        .unwrap_or_else(|| storage.domain_report().unwrap());
    assert_eq!(
        (domain.low_units, 2 * domain.free_units >= domain.low_units),
        (4, true),
        "premise: half of the mark stands free: {domain:?}"
    );
    assert_eq!(first.evicted, 0, "{first:?}");
    assert_eq!(settle(&storage), (1, 0));
    let mut reader = storage.register().unwrap();
    for n in (1..=14).filter(|n| ![2, 3].contains(n)) {
        drop(lookup(&mut reader, &key(n), RETRIES).unwrap());
    }
}

#[test]
fn the_low_unit_mark_counts_whole_charges_up_to_a_thirty_second_of_the_volume() {
    let base = DomainReport {
        members: 1_000,
        charge_units: 63,
        used_units: 100_000,
        low_units: 758,
        min_free_slots: 0,
        ..ready(6).domain_report().unwrap()
    };
    assert_eq!(
        (base.kept_run, base.escrow_units, base.in_flight_units),
        (0, 0, 0)
    );
    let placed = DomainReport {
        ordered: true,
        ..base
    };
    let rows = [
        ("one free run as long as the mark", base, 758, 756, false),
        ("one free run a unit under the mark", base, 757, 756, true),
        (
            "free units as many as the mark, one of them in a run shorter than the smallest extent of late",
            DomainReport {
                unfit_units: 1,
                ..base
            },
            758,
            756,
            true,
        ),
        (
            "one free unit more beside that run",
            DomainReport {
                unfit_units: 1,
                ..base
            },
            759,
            756,
            false,
        ),
        (
            "twelve charges beside such runs on a volume whose victims leave by place",
            DomainReport {
                unfit_units: 244,
                ..placed
            },
            1_000,
            756,
            false,
        ),
        (
            "no whole charge on a volume whose victims leave by the policy's order",
            base,
            1_000,
            0,
            false,
        ),
        ("twelve charges", placed, 1_000, 756, false),
        ("eleven charges", placed, 1_000, 693, true),
        (
            "members under an eighth on a volume whose victims leave by place",
            DomainReport {
                members: 12_699,
                ..placed
            },
            1_000,
            0,
            true,
        ),
        (
            "free units past a thirty-second on a volume whose victims leave by place",
            DomainReport {
                members: 100,
                used_units: 23_400,
                ..placed
            },
            758,
            0,
            false,
        ),
        (
            "a volume whose thirty-second is under the mark",
            DomainReport {
                members: 100,
                used_units: 23_400,
                ..base
            },
            758,
            0,
            false,
        ),
        (
            "a thirty-second of the volume",
            DomainReport {
                used_units: 96_875,
                ..placed
            },
            3_125,
            0,
            true,
        ),
        (
            "past a thirty-second",
            DomainReport {
                used_units: 96_874,
                ..placed
            },
            3_126,
            0,
            false,
        ),
    ];
    for (row, base, free_units, placeable_units, short) in rows {
        let read = DomainReport {
            free_units,
            placeable_units,
            ..base
        };
        assert_eq!(read.short(), short, "{row}: {read:?}");
    }
}

#[test]
fn the_hand_keeps_at_most_sixty_four_members_at_the_head_under_a_free_slot_floor_of_a_hundred() {
    let burst = Burst::at_rest(2, 100, false);
    let mut reader = burst.storage.register().unwrap();
    let leases = [0, 1].map(|n| lookup(&mut reader, &burst_key(n), RETRIES).unwrap());
    burst.publish(100);
    let mut removed = Vec::new();
    for _ in 0..8 {
        removed.extend(burst.call(&mut generous()).1);
    }
    assert_eq!(
        removed,
        (2..38).collect::<Vec<u32>>(),
        "102 objects were bound and no call read the watermarks as met. The hand keeps the 64 newest, \
         so it takes the 36 older members that no lease holds"
    );
    drop(leases);
}

fn read_behind(residents: u32, fills: u32, every: u32, behind: u32) -> Vec<bool> {
    let burst = Burst::at_rest(residents, 4, true);
    let mut reads = Vec::new();
    for fill in 0..fills {
        let published = burst.publish(1).start;
        burst.call(&mut generous());
        if fill >= behind && (fill - behind).is_multiple_of(every) {
            reads.push(burst.found(published - behind));
        }
    }
    let members = burst.storage.domain_report().unwrap().members;
    assert!(
        members <= residents as usize + 1,
        "premise: the pool stays full: {members} members"
    );
    reads
}

#[test]
fn a_reader_inside_a_tenth_of_the_pool_behind_each_fourth_fill_never_finds_its_key_gone() {
    let reads = read_behind(60, 60 * 40, 4, 3);
    let gone = reads.iter().filter(|hit| !**hit).count();
    assert_eq!(
        (reads.len(), gone),
        (600, 0),
        "the hand returns to the tail at the newest six members, so a fill three fills old stands at its read"
    );
}

#[test]
fn a_reader_a_third_of_the_pool_behind_each_fourth_fill_hits_in_every_stretch_of_six_pool_lengths()
{
    let reads = read_behind(60, 60 * 40, 4, 20);
    let stretch = 6 * 60 / 4;
    for (at, reads) in reads.chunks(stretch).enumerate().skip(1) {
        let hits = reads.iter().filter(|hit| **hit).count();
        assert!(
            5 * hits >= reads.len(),
            "stretch {at}: {hits} of {} reads hit. The hand returns to the tail behind four victims a member \
             taken from members bound since it left, so no stretch of six pool lengths passes with every \
             fill gone ahead of its read",
            reads.len()
        );
    }
}

fn stands(storage: &Storage<TestPlatform>, id: super::allocation::AllocationId) -> bool {
    use super::word::{ABANDONED, STATE, incarnation};
    let live = storage.live_pool().unwrap();
    let current = live.records()[id.slot_index()]
        .ident
        .load(std::sync::atomic::Ordering::Relaxed);
    current & (STATE | ABANDONED) == super::tables::SlotState::Resident.bits()
        && incarnation(current) == id.incarnation()
}

fn met_reading(storage: &Storage<TestPlatform>) -> bool {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let met = access.tables().domain.bound_since == 0;
    access.release();
    met
}

fn read_keys(storage: &Storage<TestPlatform>, keys: impl IntoIterator<Item = u8>) {
    let mut reader = storage.register().unwrap();
    for n in keys {
        drop(lookup(&mut reader, &key(n), RETRIES).unwrap());
    }
}

fn gone(storage: &Storage<TestPlatform>, keys: impl IntoIterator<Item = u8>) -> Vec<u8> {
    let mut reader = storage.register().unwrap();
    let absent = |n: &u8| lookup(&mut reader, &key(*n), RETRIES).is_err();
    keys.into_iter().filter(absent).collect()
}

fn published_into_a_short_volume(
    storage: &Storage<TestPlatform>,
    n: u8,
    body: &[u8],
) -> (usize, usize) {
    let id = super::lookup_tests::publish(storage, key(n), u64::MAX, body);
    assert!(
        !met_reading(storage),
        "premise: key {n} is bound behind the last met reading"
    );
    let members = storage.domain_report().unwrap().members;
    let (mut first, mut all) = (None, 0);
    for call in 0..64 {
        let report = maintain(storage);
        assert!(
            stands(storage, id),
            "call {call}: the object just published under key {n} stands: {report:?}"
        );
        assert!(
            report.headroom.visited <= 2 * members + 2,
            "call {call}: the hand ends inside two turns of {members} members: {report:?}"
        );
        first.get_or_insert(report.evicted);
        all += report.evicted;
        if report.evicted == 0 && met_reading(storage) {
            return (first.unwrap(), all);
        }
    }
    panic!(
        "key {n}: no reading is met inside 64 calls: {:?}",
        storage.domain_report()
    );
}

#[test]
fn tables_short_at_their_first_reading_evict_from_the_tail_and_keep_the_next_publish_until_a_met_reading()
 {
    let storage = storage_with(Some(watermarks(4, 2)));
    let keys = fill_big(&storage);
    assert_eq!(keys.len(), 15);
    assert!(
        !met_reading(&storage),
        "premise: no reading stands, as behind a start that served no client"
    );
    let first = maintain(&storage);
    assert_eq!(
        (first.evicted, first.headroom.visited),
        (3, 3),
        "one unit is free under a mark of four: the hand takes the three oldest, one visit each: {first:?}"
    );
    for _ in 0..8 {
        maintain(&storage);
    }
    assert_eq!(storage.maintain_totals().evicted, 3);
    assert_eq!(
        published_into_a_short_volume(&storage, 16, &[16; 100]),
        (1, 1),
        "the publish leaves three units free, and the first call takes one member"
    );
    assert_eq!(gone(&storage, 1..=16), [1, 2, 3, 4]);
}

#[test]
fn a_volume_whose_every_object_was_read_keeps_the_one_just_published_and_takes_the_oldest() {
    let storage = storage_with(Some(watermarks(3, 2)));
    for n in 1..=13 {
        publish_big(&storage, n);
    }
    assert_eq!(maintain(&storage).evicted, 0, "three units are free");
    assert!(met_reading(&storage));
    read_keys(&storage, 1..=13);
    assert_eq!(
        published_into_a_short_volume(&storage, 14, &[14; 100]),
        (1, 1),
        "the hand clears thirteen bits, passes the object just published and takes the oldest"
    );
    assert_eq!(gone(&storage, 1..=14), [1]);
}

fn spread_marks(low_units: u64, retired_units: u64) -> VolumeWatermarks {
    VolumeWatermarks {
        low_units,
        min_free_slots: 2,
        retired_units,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    }
}

#[test]
fn sizes_from_one_unit_to_the_largest_keep_each_object_just_published_until_a_met_reading() {
    let largest = 8;
    let cap = resident(largest).len();
    let storage = storage_arena(64, Some(spread_marks(9, 9)), cap, 1, 0, SLOTS);
    let sizes = [8, 1, 4, 2];
    let mut n = 0u8;
    let mut evicted = 0;
    for round in 0..24 {
        n += 1;
        let units = sizes[round % sizes.len()];
        let free = storage.domain_report().unwrap().free_units;
        assert!(
            free >= 9,
            "round {round}: the met reading left room for the largest: {free}"
        );
        let (_, all) = published_into_a_short_volume(&storage, n, &resident(units));
        evicted += all;
    }
    assert!(
        evicted >= 5,
        "the volume of 64 units took 90 units of objects: {evicted} evictions"
    );
}

#[test]
fn one_large_object_the_allowance_refuses_among_read_small_ones_keeps_the_object_just_published() {
    let cap = resident(8).len();
    let storage = storage_arena(32, Some(spread_marks(11, 9)), cap, 1, 0, SLOTS);
    publish_big(&storage, 1);
    let large = super::lookup_tests::publish(&storage, key(2), u64::MAX, &resident(8));
    for n in 3..=14 {
        publish_big(&storage, n);
    }
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(14), RETRIES).unwrap();
    super::attempt_tests::invalidate(&storage, &key(14)).unwrap();
    assert_eq!(maintain(&storage).evicted, 0, "eleven units are free");
    assert!(met_reading(&storage));
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (
            domain.retired_units,
            domain.in_flight_units,
            domain.free_units
        ),
        (1, 0, 11),
        "premise: the lease holds one retired unit that no service returns"
    );
    read_keys(&storage, 3..=13);
    let (first, all) = published_into_a_short_volume(&storage, 15, &resident(2));
    assert_eq!(
        (first, all),
        (2, 2),
        "nine units are free under a mark of eleven: the oldest small object goes, the large one exceeds the \
         room that two retired units leave of an allowance of nine, and of the members that fit the first \
         read one goes"
    );
    assert!(stands(&storage, large), "the large object stands");
    assert_eq!(gone(&storage, 1..=15), [1, 3, 14]);
    drop(lease);
}

#[test]
fn an_oldest_member_that_exceeds_the_retired_allowance_leaves_the_hand_on_its_member() {
    let cap = resident(8).len();
    let storage = storage_arena(32, Some(spread_marks(11, 9)), cap, 1, 0, SLOTS);
    let mut reader = storage.register().unwrap();
    let mut slots = [usize::MAX; 7];
    for n in 1..=6_u8 {
        let units = if n == 1 { 8 } else { 1 };
        let id = super::lookup_tests::publish(&storage, key(n), u64::MAX, &resident(units));
        slots[usize::from(n)] = id.slot_index();
        if n != 3 {
            drop(lookup(&mut reader, &key(n), RETRIES).unwrap());
        }
    }
    let lease = lookup(&mut reader, &key(6), RETRIES).unwrap();
    super::attempt_tests::invalidate(&storage, &key(6)).unwrap();
    let step = || {
        let report = storage.evict_step(&mut generous(), |_, _| true).unwrap();
        let victim = match report.commit {
            Some(Commit::Evicted { victim, .. }) => victim.slot_index(),
            other => panic!("premise: a victim: {other:?}"),
        };
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        (victim, access.tables().domain.hand as usize)
    };
    assert_eq!(step(), (slots[3], slots[4]), "premise: the hand");
    storage.maintain.horizon.stand(5, 6);
    assert_eq!(
        step(),
        (slots[2], slots[4]),
        "key 1, of eight units, is older than the hits, and one retired unit under a lease leaves less than that of \
         an allowance of nine. Of the members that fit, the one unread is key 2. The hand stays on key 4: the form \
         that returns it to the refused member puts it on key 1, which it never left for"
    );
    drop(lease);
}

#[test]
fn a_met_reading_ends_the_keeping_of_the_members_bound_ahead_of_it() {
    let storage = storage_with(Some(watermarks(12, 4)));
    assert_eq!(
        maintain(&storage).evicted,
        0,
        "the empty volume's reading is met"
    );
    for n in 1..=4 {
        publish_big(&storage, n);
    }
    assert_eq!(maintain(&storage).evicted, 0, "twelve units are free");
    assert!(met_reading(&storage));
    read_keys(&storage, [1]);
    assert_eq!(
        published_into_a_short_volume(&storage, 5, &[5; 100]),
        (1, 1)
    );
    assert_eq!(
        gone(&storage, 1..=5),
        [2],
        "the oldest was read and the four at rest were bound ahead of the met reading, so the second oldest \
         goes; a clock never stored at a met reading would keep it among the four newest and take the oldest"
    );
}

#[test]
fn a_member_bound_ahead_of_the_met_reading_is_not_kept_in_the_place_of_a_newer_one_that_left() {
    let storage = storage_with(Some(watermarks(3, 2)));
    for n in 1..=13 {
        publish_big(&storage, n);
    }
    assert_eq!(maintain(&storage).evicted, 0, "three units are free");
    assert!(met_reading(&storage));
    read_keys(&storage, 1..=12);
    let kept = super::lookup_tests::publish(&storage, key(14), u64::MAX, &[14; 100]);
    publish_big(&storage, 15);
    super::attempt_tests::invalidate(&storage, &key(15)).unwrap();
    let _ = storage.certify(&mut generous()).unwrap();
    storage.service(&mut generous()).unwrap();
    assert_eq!(storage.domain_report().unwrap().free_units, 2);
    let report = maintain(&storage);
    assert_eq!(report.evicted, 1, "{report:?}");
    assert!(
        stands(&storage, kept),
        "key 14 was bound behind the met reading"
    );
    assert_eq!(
        gone(&storage, 1..=15),
        [13, 15],
        "keys 1 to 12 were read and key 13 was bound ahead of the met reading, so it goes; the two binds \
         behind the reading keep key 14, and key 15 left"
    );
}

#[test]
fn a_pool_that_nobody_reads_goes_from_the_tail_uncounted_and_a_read_tail_stays_at_the_next_fill() {
    let burst = Burst::at_rest(20, 4, true);
    let sweep = |burst: &Burst| {
        let domain = burst.storage.domain_report().unwrap();
        (domain.sweep_step, domain.sweep_taken)
    };
    let mut removed = Vec::new();
    for _ in 0..400 {
        burst.publish(1);
        removed.extend(burst.call(&mut generous()).1);
    }
    assert_eq!(
        removed,
        (0..400).collect::<Vec<u32>>(),
        "each fill sends the oldest member"
    );
    let counted = sweep(&burst);
    assert!(burst.found(400), "premise: one read of the tail finds it");
    burst.publish(1);
    let removed = burst.call(&mut generous()).1;
    assert_eq!(
        (removed, burst.found(400)),
        (vec![401], true),
        "the hand clears the read tail's bit and takes the unread member beside it; the tail stands"
    );
    assert_eq!(
        counted,
        (21, 0),
        "the sweep began at the first victim, behind 21 publications; each of the 400 victims was the tail when \
         the hand chose it, so the sweep counted none"
    );
}

#[test]
fn a_candidate_the_allowance_refuses_call_after_call_counts_in_the_sweep_once_when_it_leaves() {
    let cap = resident(8).len();
    let storage = storage_arena(32, Some(spread_marks(11, 9)), cap, 1, 0, SLOTS);
    let sweep = || {
        let domain = storage.domain_report().unwrap();
        (domain.sweep_step, domain.sweep_taken)
    };
    for n in 1..=22 {
        publish_big(&storage, n);
    }
    assert_eq!(
        maintain(&storage).evicted,
        1,
        "ten units are free of eleven"
    );
    assert_eq!(sweep(), (22, 0), "premise: the sweep began behind 22 binds");
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(22), RETRIES).unwrap();
    super::attempt_tests::invalidate(&storage, &key(22)).unwrap();
    assert_eq!(maintain(&storage).evicted, 0, "eleven units are free");
    read_keys(&storage, 2..=21);
    let large = super::lookup_tests::publish(&storage, key(23), u64::MAX, &resident(8));
    for n in 24..=25 {
        publish_big(&storage, n);
    }
    let mut evicted = 0;
    for call in 0..2 {
        let report = maintain(&storage);
        evicted += report.evicted;
        assert!(
            stands(&storage, large),
            "call {call}: eight units exceed the room the lease's retired unit leaves of an allowance of \
             nine: {report:?}"
        );
    }
    assert!(
        evicted >= 2,
        "premise: the hand chose the large object ahead of {evicted} victims"
    );
    assert_eq!(
        (sweep(), gone(&storage, [24, 25])),
        ((22, 0), vec![]),
        "the large object was bound behind the sweep's start and stands, and each victim was bound ahead of it, \
         so the sweep counts none"
    );
    drop(lease);
    let _ = storage.certify(&mut generous()).unwrap();
    storage.service(&mut generous()).unwrap();
    let free = storage.domain_report().unwrap().free_units;
    for n in 0..free.saturating_sub(10) {
        publish_big(&storage, 26 + n as u8);
    }
    let report = maintain(&storage);
    assert!(
        !stands(&storage, large),
        "the large object fits: {report:?}"
    );
    assert_eq!(sweep(), (22, 1), "the large object counts at its commit");
}

#[test]
fn every_fill_read_inside_a_tenth_of_the_pool_behind_its_publication_is_found() {
    for (residents, behind) in [(60, 3), (60, 5), (200, 5), (200, 15)] {
        let reads = read_behind(residents, residents * 30, 1, behind);
        let gone = reads.iter().filter(|hit| !**hit).count();
        assert_eq!(
            gone,
            0,
            "a pool of {residents} members, each fill read {behind} fills behind its publication: {gone} of {} \
             reads found the key gone",
            reads.len()
        );
    }
}

/// A volume of 64 units under a low-unit mark of 16 that held 63 residents of one unit, less the residents of
/// `freed`, whose units have returned.
fn pool_under_a_mark_of_sixteen(freed: &[u8]) -> Storage<TestPlatform> {
    let body_cap = 4 * crate::storage::IO_UNIT - 2048;
    let storage = storage_arena(64, Some(watermarks(16, 1)), body_cap, 1, 0, 96);
    for n in 1..=63u8 {
        publish_big(&storage, n);
    }
    for &n in freed {
        super::attempt_tests::invalidate(&storage, &key(n)).unwrap();
    }
    let _ = storage.certify(&mut generous()).unwrap();
    storage.service(&mut generous()).unwrap();
    storage
}

#[test]
fn a_call_takes_two_victims_from_a_volume_under_its_mark_unless_a_fill_waits_or_half_the_mark_is_gone()
 {
    const APART: [u8; 9] = [2, 9, 16, 23, 30, 37, 44, 51, 58];
    let storage = pool_under_a_mark_of_sixteen(&APART);
    let at_rest = storage.domain_report().unwrap();
    assert_eq!(
        (
            at_rest.free_units,
            at_rest.longest_run,
            at_rest.kept_run,
            at_rest.members
        ),
        (10, 1, 0, 54),
        "premise: ten free units lie apart, six under the mark and two over half of it, and no fill asked for a run"
    );
    let calls: Vec<usize> = (0..4).map(|_| maintain(&storage).evicted).collect();
    assert_eq!(
        calls,
        [2, 2, 2, 0],
        "the six units the volume lacks leave in three calls. The wrong form takes the six in the first call"
    );

    let storage = pool_under_a_mark_of_sixteen(&APART);
    assert_eq!(maintain(&storage).evicted, 2);
    for n in 64..=66u8 {
        publish_big(&storage, n);
    }
    let calls: Vec<usize> = (0..4).map(|_| maintain(&storage).evicted).collect();
    assert_eq!(
        calls,
        [3, 2, 2, 0],
        "three fills behind the first call take three units, so the second call takes three victims and leaves \
         the volume as short as the first left it. The wrong form takes two victims in each call whatever \
         arrived, and its free units fall with each fill"
    );

    let storage = pool_under_a_mark_of_sixteen(&APART);
    let refused = storage
        .reserve(
            Some(0),
            Some(4 * crate::storage::IO_UNIT - 2048),
            &mut generous(),
        )
        .map(drop);
    assert_eq!(refused, Err(ReserveError::PayloadFull));
    assert_eq!(storage.domain_report().unwrap().kept_run, 4);
    let first = maintain(&storage).evicted;
    assert!(
        first >= 6,
        "a fill of four units found no run, so the first call takes the six units the volume lacks: {first}"
    );

    let storage = pool_under_a_mark_of_sixteen(&APART[..3]);
    assert_eq!(storage.domain_report().unwrap().free_units, 4);
    assert_eq!(
        maintain(&storage).evicted,
        12,
        "four free units are under half of the mark, so the first call takes the twelve units the volume lacks"
    );
}

/// One caller of the maintenance stage over its own storage. The caller `by_word` leaves a call out while the
/// call before it was settled and [`Storage::maintain_due`] reads `false`; the other caller calls in every turn.
struct Caller<'s> {
    storage: &'s Storage<TestPlatform>,
    by_word: bool,
    calls: u64,
    reader: super::Registration<'s, TestPlatform>,
    lease: Option<(u64, super::ExtentLease<'s, TestPlatform>)>,
    claims: Vec<(u64, bool, u8, super::ExtentReservation<'s, TestPlatform>)>,
    attempts: Vec<(u64, super::FillAttempt<'s, TestPlatform>)>,
}

/// What one turn's call did in each stage: fill service returned a record, certification moved the certificate,
/// slot service returned an extent, expiry removed a resident, eviction took a victim.
type Acts = [bool; 5];

impl<'s> Caller<'s> {
    fn over(storage: &'s Storage<TestPlatform>, by_word: bool) -> Self {
        Self {
            storage,
            by_word,
            calls: 0,
            reader: storage.register().unwrap(),
            lease: None,
            claims: Vec::new(),
            attempts: Vec::new(),
        }
    }

    fn free_fill_records(&self) -> usize {
        let free = |record: &super::fill::Record| *record == super::fill::Record::Free;
        super::attempt_tests::records(self.storage)
            .iter()
            .filter(|record| free(record))
            .count()
    }

    /// The turn's maintenance stage. `ended` holds when a fill attempt ended in the turn, which its owner reports
    /// to the stage.
    fn maintain(&mut self, ended: bool) -> Acts {
        let settled = matches!(self.storage.maintain_due(), MaintainDue::Settled { .. });
        if self.by_word && settled && !ended {
            return [false; 5];
        }
        let free = self.free_fill_records();
        let report = maintain(self.storage);
        self.calls += 1;
        [
            self.free_fill_records() > free,
            report.certify.ran && report.certify_stall.is_none(),
            report.reclaimed_bytes > 0,
            report.expired > 0,
            report.evicted > 0,
        ]
    }

    /// One turn of the drawn history: the acts that fall due, the drawn act, then the maintenance stage.
    fn turn(&mut self, turn: u64, act: Drawn) -> Acts {
        let storage = self.storage;
        if self.lease.as_ref().is_some_and(|(due, _)| *due <= turn) {
            self.lease = None;
        }
        let (due, held): (Vec<_>, Vec<_>) = std::mem::take(&mut self.claims)
            .into_iter()
            .partition(|(due, ..)| *due <= turn);
        self.claims = held;
        for (_, publishes, n, mut claim) in due {
            if !publishes {
                continue;
            }
            claim.mark_written();
            if let Ok(completed) = claim.complete(key(n), u64::MAX, &mut generous()) {
                let _ = completed.publish(RETRIES, &mut generous());
            }
        }
        let attempts = self.attempts.len();
        self.attempts.retain(|(due, _)| *due > turn);
        let ended = self.attempts.len() != attempts;
        match act {
            Drawn::Idle => {}
            Drawn::Publish { n, units, deadline } => {
                if let Ok(mut claim) = reserve_units(storage, units) {
                    claim.mark_written();
                    if let Ok(completed) = claim.complete(key(n), deadline, &mut generous()) {
                        let _ = completed.publish(RETRIES, &mut generous());
                    }
                }
            }
            Drawn::Claim {
                n,
                units,
                turns,
                publishes,
            } => {
                if let Ok(claim) = reserve_units(storage, units) {
                    self.claims.push((turn + turns, publishes, n, claim));
                }
            }
            Drawn::Invalidate { n } => {
                let _ = super::attempt_tests::invalidate(storage, &key(n));
            }
            Drawn::Attempt { n, turns } => {
                if let Ok(attempt) = super::attempt_tests::begin(storage, &key(n)) {
                    self.attempts.push((turn + turns, attempt));
                }
            }
            Drawn::Lease { n, turns } => {
                if let Ok(lease) = lookup(&mut self.reader, &key(n), RETRIES) {
                    self.lease = Some((turn + turns, lease));
                }
            }
            Drawn::Clock { ticks } => storage.platform.ticks(&[Some(ticks)]),
        }
        self.maintain(ended)
    }
}

fn reserve_units(
    storage: &Storage<TestPlatform>,
    units: usize,
) -> Result<super::ExtentReservation<'_, TestPlatform>, ReserveError> {
    let body = units * crate::storage::IO_UNIT - 300;
    storage.reserve(Some(4), Some(body), &mut generous())
}

/// One act of a drawn history. `n` names the key, `turns` the turns an act holds what it took.
#[derive(Debug, Clone, Copy)]
enum Drawn {
    Idle,
    Publish {
        n: u8,
        units: usize,
        deadline: u64,
    },
    Claim {
        n: u8,
        units: usize,
        turns: u64,
        publishes: bool,
    },
    Invalidate {
        n: u8,
    },
    Attempt {
        n: u8,
        turns: u64,
    },
    Lease {
        n: u8,
        turns: u64,
    },
    Clock {
        ticks: u64,
    },
}

/// A history of `turns` acts drawn from `seed`: half of the turns idle, and each key published or claimed once.
fn drawn_history(seed: u64, turns: u64) -> Vec<Drawn> {
    const SECOND: u64 = 1_000_000_000;
    let mut stream = super::seeded::SplitMix64::new(seed);
    let mut next = 0u8;
    let mut clock = 1;
    (0..turns)
        .map(|_| {
            let units = 1 + stream.below(3) as usize;
            let turns = 1 + stream.below(24);
            let earlier = 1 + stream.below(u64::from(next.max(1))) as u8;
            match stream.below(20) {
                0..=3 if next < 250 => {
                    next += 1;
                    // One publication in three carries a deadline inside the history's clock.
                    let deadline = match stream.below(3) {
                        0 => (2 + stream.below(4)) * SECOND,
                        _ => u64::MAX,
                    };
                    Drawn::Publish {
                        n: next,
                        units,
                        deadline,
                    }
                }
                4..=5 if next < 250 => {
                    next += 1;
                    Drawn::Claim {
                        n: next,
                        units,
                        turns,
                        publishes: stream.below(2) == 0,
                    }
                }
                6 => Drawn::Invalidate { n: earlier },
                7 if next < 250 => {
                    next += 1;
                    Drawn::Attempt { n: next, turns }
                }
                8 => Drawn::Lease { n: earlier, turns },
                9 => {
                    clock += stream.below(2) * SECOND;
                    Drawn::Clock { ticks: clock }
                }
                _ => Drawn::Idle,
            }
        })
        .collect()
}

/// The storage of the both-arms case: 24 units and 40 slots under marks of six units and four slots, admitting
/// objects of three units.
fn drawn_storage() -> Storage<TestPlatform> {
    let body_cap = 3 * crate::storage::IO_UNIT - 300;
    storage_arena(24, Some(watermarks(6, 4)), body_cap, 1, 0, SLOTS)
}

#[test]
fn a_caller_that_asks_the_word_acts_in_each_stage_in_the_turns_of_a_caller_that_calls_in_every_turn()
 {
    const SEEDS: u64 = 400;
    const TURNS: u64 = 160;
    let (mut reached, mut calls) = ([0u32; 5], [0u64; 2]);
    for seed in 0..SEEDS {
        let history = drawn_history(seed, TURNS);
        let storages = [drawn_storage(), drawn_storage()];
        let mut every = Caller::over(&storages[0], false);
        let mut word = Caller::over(&storages[1], true);
        let mut acted = [false; 5];
        for (turn, act) in history.iter().enumerate() {
            let in_every = every.turn(turn as u64, *act);
            let by_word = word.turn(turn as u64, *act);
            assert_eq!(
                by_word, in_every,
                "seed {seed}, turn {turn}, behind {act:?}: the stages that acted, of fill service, \
                 certification, slot service, expiry and eviction. A word that misses an input leaves out the \
                 call that acts in this turn"
            );
            for (acted, now) in acted.iter_mut().zip(in_every) {
                *acted |= now;
            }
        }
        for (reached, acted) in reached.iter_mut().zip(acted) {
            *reached += u32::from(acted);
        }
        calls[0] += every.calls;
        calls[1] += word.calls;
    }
    assert!(
        reached.iter().all(|histories| *histories >= 40),
        "premise: each stage acts in forty histories or more: {reached:?}"
    );
    assert!(
        2 * calls[1] < calls[0],
        "premise: the word leaves out more than half of the calls: {calls:?}"
    );
}

#[test]
fn a_call_that_cleared_the_marks_of_read_members_and_took_no_victim_leaves_the_next_call_due() {
    const APART: [u8; 9] = [2, 9, 16, 23, 30, 37, 44, 51, 58];
    let storage = pool_under_a_mark_of_sixteen(&APART);
    let mut reader = storage.register().unwrap();
    for n in (1..=63u8).filter(|n| !APART.contains(n)) {
        drop(lookup(&mut reader, &key(n), RETRIES).unwrap());
    }
    // Twice the least allowance funds a part of the hand's pass over the 54 read members in one call.
    let work = 2 * storage.maintain_minimum();
    let mut cleared = 0;
    let mut calls = 0;
    let taken = loop {
        let report = open(storage.maintain(&mut WorkBudget::new(work)));
        calls += 1;
        assert!(
            calls <= 54,
            "the hand reaches a member whose mark it cleared"
        );
        if report.evicted > 0 {
            break report.evicted;
        }
        assert!(
            report.headroom.visited > 0 && report.more_work,
            "premise: a call ahead of the first victim passes read members and reports more work: {report:?}"
        );
        cleared += report.headroom.visited;
        assert_eq!(
            storage.maintain_due(),
            MaintainDue::Now,
            "behind a call that passed {} read members, cleared their marks and took no victim, the next call is \
             due with no input moved. A word that reads a call settled once it took no victim leaves the volume \
             six units under its mark",
            report.headroom.visited
        );
    };
    assert!(
        cleared >= 14 && taken >= 1,
        "premise: the calls ahead of the first victim cleared the marks of {cleared} members, and the call \
         behind them took {taken}"
    );
}

/// Reads every key of `keys` once through one registration.
fn read_each(burst: &Burst, keys: std::ops::Range<u32>) {
    let mut reader = burst.storage.register().unwrap();
    for n in keys {
        assert!(
            lookup(&mut reader, &burst_key(n), RETRIES).is_ok(),
            "premise: key {n} stands"
        );
    }
}

#[test]
fn a_call_over_1_300_read_residents_visits_512_members_and_the_third_call_takes_the_oldest() {
    use super::evict::HAND_PASS;
    let burst = Burst::at_rest(1_300, 4, true);
    read_each(&burst, 0..1_300);
    burst.publish(1);
    let mut calls = Vec::new();
    for _ in 0..3 {
        let (report, removed) = burst.call(&mut generous());
        calls.push((report.headroom.visited, removed, report.more_work));
    }
    assert_eq!(
        HAND_PASS, 512,
        "premise: the bound the counts below are worked from"
    );
    assert_eq!(
        calls[..2],
        [(512, vec![], true), (512, vec![], true)],
        "each call's visits, the keys it removed and whether it asks for another call, at an allowance that \
         funds 13,000 visits: the hand passes 512 read residents in each of two calls and each asks for the \
         next. The wrong form visits all 1,302 members in the first call, as far as its allowance reaches"
    );
    assert_eq!(
        (calls[2].0, &calls[2].1),
        (278, &vec![0]),
        "the third call passes the last 276 read residents and the object just published, returns to the \
         tail and takes the oldest resident"
    );
}

/// 1,000 residents of one unit under a mark of 80, of the free slots or with `units` of the free units, at rest
/// with the mark just met. The volume then owes the mark one for each fill.
fn at_a_mark_of_eighty(units: bool) -> Burst {
    let (marks, held, slots) = match units {
        true => (watermarks(80, 4), 1_000 + 80, 1_200),
        false => (watermarks(2, 80), 2 * 1_080, 1_080),
    };
    let burst = Burst {
        storage: storage_arena(held, Some(marks), 200, 1, 0, slots),
        residents: 1_000,
        published: Cell::new(0),
    };
    burst.publish(1_000);
    let rest = maintain(&burst.storage);
    let domain = rest.domain.expect("premise: the call reads the domain");
    let read = match units {
        true => domain.free_units,
        false => domain.free_slots as u64,
    };
    assert_eq!((rest.evicted, read), (0, 80), "premise: {domain:?}");
    burst
}

/// The keys that calls of `work` steps remove until one finds the marks met, and the most members a call visited.
fn removed_until_met(burst: &Burst, work: usize) -> (Vec<u32>, usize) {
    let (mut removed, mut most) = (Vec::new(), 0);
    for _ in 0..4_000 {
        let (report, keys) = burst.call(&mut WorkBudget::new(work));
        removed.extend(keys);
        most = most.max(report.headroom.visited);
        if report.domain.is_some_and(|domain| !domain.short()) {
            return (removed, most);
        }
    }
    panic!("premise: the calls meet the marks: {removed:?}");
}

#[test]
fn a_volume_that_owes_over_an_eighth_of_a_mark_takes_each_64th_read_resident_in_a_row_down_to_the_eighth()
 {
    let sixty_fourths = |victims: u32| (1..=victims).map(|row| 64 * row - 1);
    for units in [false, true] {
        for (fills, owed_over) in [(10, 0), (11, 1), (25, 15)] {
            let burst = at_a_mark_of_eighty(units);
            read_each(&burst, 0..1_000);
            burst.publish(fills);
            let (removed, most) = removed_until_met(&burst, 1 << 16);
            let expected: Vec<u32> = sixty_fourths(owed_over)
                .chain(0..fills as u32 - owed_over)
                .collect();
            assert_eq!(
                removed, expected,
                "{fills} fills owe a mark of 80 {fills}, of units: {units}, and one part in eight is 10. For \
                 each victim owed beyond 10 the hand clears 63 marks and takes the 64th read resident. At 10 \
                 it passes every read resident, returns to the tail at the objects just published and takes \
                 the oldest residents, whose marks it cleared. The form with no bound takes the oldest in \
                 each row, behind 1,000 visits; the form that bounds every walk takes a 64th resident at 10"
            );
            assert!(most <= super::evict::HAND_PASS, "{most} visits in a call");
        }
    }
}

#[test]
fn a_mark_that_the_fill_rate_raised_takes_no_64th_read_resident_in_a_row() {
    let burst = at_a_mark_of_eighty(false);
    burst.storage.follow_fills(100);
    burst.storage.await_runs(0, 0, 1_000_000);
    maintain(&burst.storage);
    burst.publish(10);
    let (first, _) = removed_until_met(&burst, 1 << 16);
    assert_eq!(first, (0..10).collect::<Vec<u32>>(), "premise");
    read_each(&burst, 10..1_010);
    burst.publish(10);
    burst.storage.await_runs(0, 0, 1_020_000);
    let (removed, _) = removed_until_met(&burst, 1 << 16);
    assert_eq!(
        burst.storage.domain_report().unwrap().min_free_slots,
        100,
        "premise: 20 fills in 20 ms ask 132 slots, and 100 are the most"
    );
    assert_eq!(
        removed,
        (10..40).collect::<Vec<u32>>(),
        "10 fills owe the configured mark of 80 one part in eight, so the hand passes every read resident and takes \
         the 30 oldest behind it. The form that reads the raised mark there owes 30 of 100 and takes the 64th read \
         resident of 15 rows"
    );
}

#[test]
fn a_row_of_read_residents_runs_on_through_calls_that_fund_fewer_visits_than_it_holds() {
    let burst = at_a_mark_of_eighty(false);
    read_each(&burst, 0..1_000);
    burst.publish(11);
    let least = burst.storage.maintain_minimum();
    let (removed, most) = removed_until_met(&burst, least);
    assert!(
        most < 64,
        "premise: a call at the storage's least of {least} steps ends inside a row: {most} visits"
    );
    assert_eq!(
        removed,
        [63, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9],
        "the first victim is the 64th read resident, over the calls that its row spans. The wrong form counts \
         a row anew in each call, reaches no 64th resident and takes the oldest behind 1,000 visits"
    );
}

#[test]
fn a_whole_row_that_ends_at_an_object_just_published_and_read_takes_the_oldest_resident() {
    let burst = at_a_mark_of_eighty(false);
    burst.publish(40);
    read_each(&burst, 0..1_040);
    let (removed, _) = removed_until_met(&burst, 1 << 16);
    let expected: Vec<u32> = (1..=15).map(|row| 64 * row - 1).chain(0..25).collect();
    assert_eq!(
        removed, expected,
        "1,040 members are read and the volume owes 40 slots of a mark of 80. The hand takes the last read \
         resident of 15 rows. The 16th row ends at key 1,023, one of the 40 bound since the marks were last \
         met, so the hand passes it and the rest of them, returns to the tail and takes the oldest residents, \
         whose marks it cleared. The form that ends a row at any member takes key 1,023 behind its PUT"
    );
}

#[test]
fn a_calm_mix_loses_its_unread_residents_alone_behind_rows_of_190_read_ones() {
    let burst = at_a_mark_of_eighty(false);
    let mut removed = Vec::new();
    for round in 0..4 {
        for row in 0..5 {
            read_each(&burst, 200 * row..200 * row + 190);
        }
        burst.publish(10);
        removed.extend(removed_until_met(&burst, 1 << 16).0);
        assert_eq!(removed.len(), 10 * (round + 1), "a victim for each fill");
    }
    let unread: Vec<u32> = (0..4)
        .flat_map(|row| 200 * row + 190..200 * row + 200)
        .collect();
    assert_eq!(
        removed, unread,
        "10 fills a round owe a mark of 80 one part in eight of it, so in each round the hand passes the 190 \
         read residents at its place and takes the 10 unread ones behind them, and no read resident goes. The \
         form that ends each walk at the 64th read resident takes three read ones in each round"
    );
}

#[test]
fn a_pass_over_600_unpublished_residents_reads_blocked_at_the_call_that_ends_it() {
    let storage = storage_arena(2 * 604 + 2, Some(watermarks(2, 4)), 200, 1, 0, 604);
    storage.platform.ticks(&[Some(1)]);
    let burst = Burst {
        storage,
        residents: 0,
        published: Cell::new(0),
    };
    let held: Vec<_> = (0..600_u32)
        .map(|n| {
            let mut claim = burst
                .storage
                .reserve(Some(4), Some(100), &mut generous())
                .expect("premise: a free slot for each resident");
            claim.mark_written();
            let completed = claim.complete(burst_key(1_000 + n), u64::MAX, &mut generous());
            let Ok(completed) = completed else {
                panic!("premise: the resident binds");
            };
            completed
        })
        .collect();
    burst.publish(1);
    let blocked: Vec<bool> = (0..2)
        .map(|_| burst.call(&mut generous()).0.blocked_by_readers_or_io)
        .collect();
    assert_eq!(
        blocked,
        [false, true],
        "a pass from the tail over 600 residents that are bound and not published, and the object just \
         published, ends in the second call of 512 visits, and that call reads the volume as blocked. The \
         wrong form begins each call's walk anew, takes the second call's walk for a pass that began in the \
         middle of the queue, and reads no call as blocked"
    );
    drop(held);
}

const SCENE_RESIDENTS: u32 = 2_000;

/// A pool whose round holds more hits than the horizon needs to follow a list, 2^18: 19 for each of its residents.
const HORIZON_RESIDENTS: u32 = 20_000;
const SCENE_GETS: u32 = 19;

#[derive(Clone, Copy)]
enum SceneReads {
    /// The first `hot` keys of the fill, drawn evenly; `marked` reads each
    /// once ahead of the first fill.
    Set { hot: u32, marked: bool },
    /// The last `newest` keys written, drawn evenly.
    Newest { newest: u32 },
    /// The last `newest` keys written but one, and the first key of the fill as often as each of them.
    NewestAndFirst { newest: u32 },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct SceneTally {
    gets: u64,
    missed: u64,
    /// `missed` within the first `SCENE_RESIDENTS` fills.
    missed_first_round: u64,
    most_visits: usize,
}

/// A full pool of `SCENE_RESIDENTS` one-unit objects takes four times
/// `SCENE_RESIDENTS` fills of new keys. Maintenance calls follow each fill
/// until a call's report clears `more_work`, then `SCENE_GETS` reads follow,
/// and a read that finds its key gone publishes the key again.
fn read_scene(reads: SceneReads) -> SceneTally {
    read_scene_of(SCENE_RESIDENTS, reads)
}

fn read_scene_of(residents: u32, reads: SceneReads) -> SceneTally {
    let burst = Burst::at_rest(residents, 4, true);
    let mut tally = SceneTally::default();
    let mut written: Vec<u32> = (0..residents).collect();
    let put = |n: u32, tally: &mut SceneTally| {
        let mut claim = burst
            .storage
            .reserve(Some(4), Some(100), &mut generous())
            .expect("premise: a free slot for each fill");
        claim.mark_written();
        let completed = claim.complete(burst_key(n), u64::MAX, &mut generous());
        let published = completed.ok().unwrap().publish(RETRIES, &mut generous());
        published.unwrap();
        for call in 0.. {
            let report = maintain(&burst.storage);
            tally.most_visits = tally.most_visits.max(report.headroom.visited);
            if !report.more_work {
                break;
            }
            assert!(call < 64, "premise: the calls behind a fill come to rest");
        }
    };
    if let SceneReads::Set { hot, marked: true } = reads {
        read_each(&burst, 0..hot);
    }
    let mut draw = 14_u64;
    for fill in 0..4 * residents {
        put(residents + fill, &mut tally);
        written.push(residents + fill);
        let mut reader = burst.storage.register().unwrap();
        for _ in 0..SCENE_GETS {
            draw = draw
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let drawn = (draw >> 33) as usize;
            let n = match reads {
                SceneReads::Set { hot, .. } => (drawn % hot as usize) as u32,
                SceneReads::Newest { newest } => {
                    written[written.len() - 1 - drawn % newest as usize]
                }
                SceneReads::NewestAndFirst { newest } => match drawn % newest as usize {
                    0 => 0,
                    back => written[written.len() - back],
                },
            };
            tally.gets += 1;
            if lookup(&mut reader, &burst_key(n), RETRIES).is_err() {
                tally.missed += 1;
                tally.missed_first_round += u64::from(fill < residents);
                put(n, &mut tally);
                written.push(n);
            }
        }
    }
    assert_eq!(
        tally.gets,
        u64::from(4 * residents * SCENE_GETS),
        "premise: 19 reads behind each fill, four for each resident"
    );
    assert!(
        tally.most_visits <= super::evict::HAND_PASS,
        "a maintenance call visited {} members",
        tally.most_visits
    );
    let live = burst.storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let nodes = tables.queue().nodes();
    super::policy::check_domain(&nodes, tables.domain, |slot| {
        use super::tables::SlotState;
        matches!(
            live.gate_state(slot).0,
            SlotState::Resident | SlotState::Retired
        )
    });
    access.release();
    tally
}

#[test]
fn a_read_set_under_nine_tenths_of_a_full_pool_loses_no_read_object() {
    for hot in [1_200, 1_600, 1_780] {
        let tally = read_scene(SceneReads::Set { hot, marked: true });
        assert_eq!(
            tally.missed, 0,
            "{hot} of 2,000 residents are read, 19 reads a fill, and each fill is a key nobody reads. The other \
             residents and the fills stand ahead of the newest tenth, so each victim is an unread object: \
             {tally:?}"
        );
    }
}

#[test]
fn a_read_set_of_95_in_100_of_a_full_pool_loses_no_more_reads_than_5_308_of_152_000() {
    let tally = read_scene(SceneReads::Set {
        hot: 1_900,
        marked: true,
    });
    assert!(
        tally.missed <= 5_308,
        "1,900 of 2,000 residents are read, more than the nine tenths the newest tenth leaves, so the hand \
         clears each mark it meets, returns to the tail at the spared fills and takes read objects: {} of \
         152,000 reads found their key gone, 3.5 in 100, which is the hand's count in this scene with its \
         clearing spread over calls of 512 visits. A form that loses more than that here is no gain: \
         {tally:?}",
        tally.missed
    );
}

#[test]
fn readers_of_the_newest_quarter_half_and_eight_tenths_keep_their_keys_and_no_call_visits_over_512_members()
 {
    for (newest, most) in [(500, 0), (1_000, 15), (1_600, 304)] {
        let tally = read_scene(SceneReads::Newest { newest });
        assert!(
            tally.missed <= most,
            "every read asks a key drawn from the last {newest} keys written, 19 reads a fill, over a pool of \
             2,000: {} of 152,000 reads found their key gone for a bound of {most} (none; 0.01; 0.2 in 100). \
             The keys the readers have left stand at the tail with their marks, and the newest keys are the \
             readers' next, so a hand that takes the newest unread keys, or that takes a member it has just \
             cleared, loses keys the readers still ask: {tally:?}",
            tally.missed
        );
    }
}

#[test]
fn a_reader_of_the_newest_97_in_100_of_a_full_pool_loses_none_of_its_keys() {
    for newest in [18_000, 19_400] {
        let tally = read_scene_of(HORIZON_RESIDENTS, SceneReads::Newest { newest });
        assert_eq!(
            tally.missed, 0,
            "every read asks a key drawn from the last {newest} keys written, 19 reads a fill, over a pool of 20,000. \
             The keys that left the list are older than the hits, so each victim is one of them, though a read left \
             its mark. The hand alone clears those marks and, behind them, the marks of keys that the reader still \
             asks, and takes some of these: {tally:?}"
        );
    }
}

#[test]
fn a_read_set_whose_hits_suffice_for_a_horizon_loses_no_read_object() {
    for hot in [12_000, 17_800] {
        let tally = read_scene_of(HORIZON_RESIDENTS, SceneReads::Set { hot, marked: true });
        assert_eq!(
            tally.missed, 0,
            "{hot} of 20,000 residents, the oldest, are read, 19 reads a fill, and each fill is a key nobody reads. No \
             member is older than the hits, so the hand selects and each victim is an unread object, as in a pool \
             whose hits do not suffice. A horizon that rises as fast as it falls, or that names a member with no \
             margin of age, gives up the oldest of the set: {tally:?}"
        );
    }
}

#[test]
fn one_old_key_beside_a_list_of_the_newest_goes_once_a_round_and_no_key_of_the_list_goes() {
    let reads = SceneReads::NewestAndFirst { newest: 18_000 };
    let tally = read_scene_of(HORIZON_RESIDENTS, reads);
    assert!(
        tally.missed <= 5,
        "the readers ask the last 17,999 keys written and the first key of the fill, each as often as any other. A \
         round of the pool is 20,000 fills, and the oldest key goes once in each, so 80,000 fills lose it four times \
         and at the most once more. A horizon at the oldest hit stands at the old key, so the hand clears marks as if \
         no member were older than the hits: {tally:?}"
    );
}

#[test]
fn a_volume_that_owes_takes_the_members_older_than_the_hits_ahead_of_each_64th_read_resident() {
    let burst = at_a_mark_of_eighty(false);
    read_each(&burst, 0..1_000);
    burst.storage.maintain.horizon.stand(27, 1_000);
    burst.publish(25);
    let (removed, _) = removed_until_met(&burst, 1 << 16);
    let expected: Vec<u32> = (0..11)
        .chain((1..=4).map(|row| 10 + 64 * row))
        .chain(11..21)
        .collect();
    assert_eq!(
        removed, expected,
        "each of 1,000 residents was read, and the hits are rare below key 26. Key 26 has the step 27 and, \
         behind 25 fills, an age of 998, of which one part in 64 is 15, so keys 0 to 10, of the steps 1 to 11, are \
         older than the hits. They go first. The volume then owes 14 slots, four over one part in eight of its mark, \
         and the hand takes the 64th read resident of four rows from key 11 on. It owes 10 behind them, passes the \
         marks that are left and takes the ten oldest"
    );
}

#[test]
fn objects_just_published_and_read_stay_though_they_are_older_than_the_hits() {
    let burst = Burst::at_rest(2, 4, true);
    let mut reader = burst.storage.register().unwrap();
    let leases = [0, 1].map(|n| lookup(&mut reader, &burst_key(n), RETRIES).unwrap());
    burst.publish(4);
    read_each(&burst, 2..6);
    burst.storage.maintain.horizon.stand(6, 6);
    let (report, removed) = burst.call(&mut generous());
    assert_eq!(
        (removed, report.blocked_by_readers_or_io),
        (vec![], true),
        "both older members are leased, and the hits are rare below the newest object. The four objects published \
         since the volume last met its marks stay, each read once. A hand that takes every read member older than the \
         hits takes three of them: {report:?}"
    );
    drop(leases);
}

#[test]
fn the_first_round_behind_a_start_with_no_mark_loses_304_reads_of_a_set_of_1_200_and_none_behind_it()
 {
    let tally = read_scene(SceneReads::Set {
        hot: 1_200,
        marked: false,
    });
    assert!(
        tally.missed_first_round <= 304 && tally.missed == tally.missed_first_round,
        "1,200 of 2,000 residents are read from a start at which no member carries a mark: {} reads found \
         their key gone in the first 2,000 fills and {} in all, for a bound of 304, each a key that no read \
         had reached when the first victims left: {tally:?}",
        tally.missed_first_round,
        tally.missed
    );
}

#[test]
fn free_units_over_the_low_mark_beside_both_wanted_runs_leave_a_pool_of_small_members_at_rest() {
    let read = DomainReport {
        members: 7_432,
        charge_units: 63,
        used_units: 7_432,
        low_units: 758,
        min_free_slots: 0,
        free_units: 806,
        placeable_units: 126,
        longest_run: 63,
        kept_run: 63,
        runs_free: 2,
        runs_out: 0,
        runs_wanted: 2,
        ..ready(6).domain_report().unwrap()
    };
    assert!(
        !read.runs_short(),
        "premise: both wanted runs stand free: {read:?}"
    );
    assert!(
        !read.short(),
        "806 units stand free over a mark of 758 and both runs stand, so no one-unit member leaves: {read:?}"
    );
}

const SECOND_NS: u64 = 1_000_000_000;
const WIDE: usize = 2_048;
const FLOOR: usize = 8;

fn wide_key(n: usize) -> crate::index::Key {
    let mut key = [0xa5; 32];
    key[..8].copy_from_slice(&(n as u64).to_le_bytes());
    key
}

fn wide_and_full(ends: impl Fn(usize) -> bool) -> Storage<TestPlatform> {
    let cap = storage_config(WIDE).body_cap;
    let storage = storage_arena(2 * WIDE, Some(watermarks(2, FLOOR)), cap, 1, 0, WIDE);
    for n in 0..WIDE - FLOOR {
        let deadline = match ends(n) {
            true => 10 * SECOND_NS,
            false => u64::MAX,
        };
        super::lookup_tests::publish(&storage, wide_key(n), deadline, &[1; 100]);
    }
    storage.platform.ticks(&[Some(10 * SECOND_NS)]);
    storage
}

fn lean(storage: &Storage<TestPlatform>) -> MaintainReport {
    let funded = storage.maintain_minimum() + 32 * super::evict::SELECT_PER_VISIT;
    open(storage.maintain(&mut WorkBudget::new(funded)))
}

fn ended_in_the_highest_slots(call: impl Fn(&Storage<TestPlatform>) -> MaintainReport) {
    const ENDED: usize = 64;
    let storage = wide_and_full(|n| n >= WIDE - FLOOR - ENDED);
    assert_eq!(storage.expired_in_place(), Some(ENDED), "premise");
    for new in 0..2 * ENDED {
        super::lookup_tests::publish(&storage, wide_key(WIDE + new), u64::MAX, &[2; 100]);
        for calls in 0.. {
            call(&storage);
            if !storage.domain_report().unwrap().short() {
                break;
            }
            assert!(calls < 64, "key {new}: the storage stays short");
        }
    }
    let totals = storage.maintain_totals();
    assert_eq!(
        totals.expired + totals.evicted,
        2 * ENDED as u64,
        "{totals:?}"
    );
    assert_eq!(
        (totals.expired, storage.expired_in_place()),
        (ENDED as u64, Some(0)),
        "each ended resident left before the last of the living that made room: {totals:?}"
    );
}

#[test]
fn behind_a_sweep_that_found_none_each_eviction_follows_a_further_look_for_an_ended_resident() {
    ended_in_the_highest_slots(lean);
}

#[test]
#[should_panic(expected = "each ended resident left before the last of the living")]
fn negative_control_a_cursor_that_stays_in_front_of_headroom_evicts_the_living_beside_the_ended() {
    ended_in_the_highest_slots(|storage| {
        let headroom = MaintainStage::Headroom as usize;
        (storage.maintain.stage).store(headroom, std::sync::atomic::Ordering::Relaxed);
        lean(storage)
    });
}

#[test]
fn a_full_storage_refuses_none_of_256_puts_at_one_a_call_while_an_ended_resident_stands_in_each_64_slots()
 {
    const PUTS: usize = 256;
    let storage = wide_and_full(|n| n % 64 == 32);
    assert_eq!(storage.expired_in_place(), Some(WIDE / 64), "premise");
    let mut refused = 0;
    for new in 0..PUTS {
        match storage.reserve(Some(0), Some(100), &mut generous()) {
            Ok(mut claim) => {
                claim.mark_written();
                let Ok(completed) = claim.complete(wide_key(WIDE + new), u64::MAX, &mut generous())
                else {
                    panic!("key {new} completes");
                };
                completed
                    .publish(super::publish_tests::TRIES, &mut generous())
                    .unwrap();
            }
            Err(_) => refused += 1,
        }
        lean(&storage);
    }
    let totals = storage.maintain_totals();
    assert_eq!(
        refused, 0,
        "PUTs refused of {PUTS}, one a maintenance call. The wrong form evicts no living resident until the \
         sweep has covered every slot, so a PUT finds no slot while the sweep walks: {totals:?}"
    );
}
