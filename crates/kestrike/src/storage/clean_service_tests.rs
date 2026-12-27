//! `ServiceReport::pending` says whether a parked mark or a retired slot awaited return when the call
//! took the gate. A call that found neither had no obligation to return, costs its controls alone and leaves no
//! work behind.
//!
//! Each test builds an indexed storage of 512 slots with maintenance watermarks; every test but
//! `an_empty_volume_reports_nothing_pending` publishes three residents. A clean volume here is one whose ledger
//! counts no retired slot and whose pending-mark counter reads zero. Premises are named `premise:` in their
//! messages; every other check is a judgment.

use std::sync::atomic::Ordering;

use super::Maintained;
use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::lookup_tests::{key, publish, remove};
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::publish_tests::{PAGE, index_config, storage_config};
use super::release::{SERVICE_CONTROLS, ServiceReport};
use super::test_platform::TestPlatform;
use super::volume::VolumeWatermarks;
use super::{AllocationId, IO_UNIT};
use crate::index::{IndexConfig, Key};

/// Slots of the table: many more than the residents, so a walk of the table would cost far more than the
/// call's controls.
const SLOTS: usize = 512;
/// Units of the volume; each resident spans one.
const UNITS: usize = 16;
/// A deadline 100 seconds into the engine's nanosecond timeline, far past the sampled time of 1.
const DEADLINE: u64 = 100 * 1_000_000_000;
const RESIDENTS: usize = 3;
const GENEROUS: usize = 1 << 16;

/// An indexed storage of `SLOTS` slots and `UNITS` units whose watermarks ask for two free units and one free
/// slot, with `residents` published one-unit objects and the clock at 1.
fn scene(residents: usize) -> (Storage<TestPlatform>, Vec<(Key, AllocationId)>) {
    let limits = [SLOTS];
    let fills = [2usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let mut volume = super::test_volume(UNITS * IO_UNIT, SLOTS);
    volume.maintenance = Some(VolumeWatermarks {
        low_units: 2,
        min_free_slots: 1,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    });
    let config = StorageConfig {
        lease_limit: 64,
        volume,
        ..storage_config(SLOTS)
    };
    let validated = config
        .validate()
        .expect("premise: the storage configuration validates");
    let index = index
        .validate(&validated)
        .expect("premise: the index configuration validates");
    let placement = PlacementConfig { control_home: 0 };
    let storage =
        Storage::initialize_indexed(&validated, index, &placement, TestPlatform::heap(PAGE))
            .expect("premise: the storage initializes on the heap platform");
    storage.platform.ticks(&[Some(1)]);
    let published = (0..residents)
        .map(|n| {
            let k = key(0x41 + n as u8);
            (k, publish(&storage, k, DEADLINE, &[k[0]; 100]))
        })
        .collect();
    (storage, published)
}

/// `(resident slots, retired slots, pending marks)` as the ledger and the pending-mark counter hold them.
fn obligations(storage: &Storage<TestPlatform>) -> (usize, usize, usize) {
    let slots = storage
        .pool_report()
        .expect("premise: the pool reports")
        .ledger
        .expect("premise: the pool report carries the ledger")
        .slots;
    let marks = storage
        .live_pool()
        .expect("premise: the pool is live")
        .telemetry()
        .pending_marks
        .load(Ordering::Acquire);
    (slots.resident, slots.retired, marks)
}

/// One service call on an allowance of `steps`: its report and the budget it left.
fn serve(storage: &Storage<TestPlatform>, steps: usize) -> (ServiceReport, WorkBudget) {
    let mut budget = WorkBudget::new(steps);
    let report = storage
        .service(&mut budget)
        .expect("premise: an allowance of at least the service minimum is served");
    (report, budget)
}

/// The judgments for a call that found no obligation: the report says none was pending, nothing was
/// examined or returned, no pass was cut short, and the call debited its controls alone.
fn judge_idle(report: &ServiceReport, budget: &WorkBudget, steps: usize, context: &str) {
    assert!(
        !report.pending,
        "{context}: a call that found no parked mark and no retired slot reports pending == false, \
         got {report:?}"
    );
    assert!(
        !report.budget_exhausted,
        "{context}: a call with no obligation is not cut short, got {report:?}"
    );
    assert_eq!(
        (
            report.probes,
            report.visited,
            report.serviced,
            report.partial,
            report.reclaimed_bytes,
            report.held,
            report.skipped,
            report.released,
            report.awaiting_journal,
        ),
        (0, 0, 0, 0, 0, 0, 0, 0, 0),
        "{context}: a call with no obligation examines and returns nothing, got {report:?}"
    );
    assert_eq!(
        budget.remaining(),
        steps - SERVICE_CONTROLS,
        "{context}: a call with no obligation costs its controls alone"
    );
    let charged = budget.counters();
    assert_eq!(
        (
            charged.coordination_attempts,
            charged.updates,
            charged.visits,
            charged.comparisons,
            charged.hashes,
        ),
        (1, SERVICE_CONTROLS - 1, 0, 0, 0),
        "{context}: the controls are the gate attempt and the cursors' restore and save"
    );
}

/// A volume that holds residents but no parked mark and no retired slot: at the service minimum and at a
/// generous allowance the report says nothing was pending and the call costs its controls alone.
#[test]
fn a_clean_volume_with_residents_reports_nothing_pending_at_any_allowance() {
    let (storage, _published) = scene(RESIDENTS);
    assert_eq!(
        obligations(&storage),
        (RESIDENTS, 0, 0),
        "premise: the volume holds residents, no retired slot and no pending mark"
    );
    let minimum = storage.service_minimum();
    assert!(
        SERVICE_CONTROLS < minimum && minimum < SLOTS && minimum < GENEROUS,
        "premise: the minimum {minimum} funds the controls, cannot fund a walk of {SLOTS} slots, and is below \
         the generous allowance"
    );
    let mut cursors = Vec::new();
    for steps in [minimum, GENEROUS] {
        let (report, budget) = serve(&storage, steps);
        judge_idle(&report, &budget, steps, &format!("allowance {steps}"));
        cursors.push((report.first, report.park_first));
    }
    assert_eq!(
        cursors[0], cursors[1],
        "a call with no obligation leaves no work behind: both cursors rest where it found them"
    );
    assert_eq!(
        obligations(&storage),
        (RESIDENTS, 0, 0),
        "premise: service changed neither the residents nor the obligations"
    );
}

/// The control without residents: an empty volume is as clean, and its report says nothing was pending.
#[test]
fn an_empty_volume_reports_nothing_pending() {
    let (storage, _published) = scene(0);
    assert_eq!(
        obligations(&storage),
        (0, 0, 0),
        "premise: the volume holds no resident, no retired slot and no pending mark"
    );
    for steps in [storage.service_minimum(), GENEROUS] {
        let (report, budget) = serve(&storage, steps);
        judge_idle(&report, &budget, steps, &format!("allowance {steps}"));
    }
}

/// The Reclaim stage of `maintain` on the clean volume: whenever it runs it visits nothing and is done, the
/// funded calls reach a report with no more work, and a service call afterwards still says nothing was pending.
#[test]
fn reclaim_on_a_clean_volume_is_done_and_maintenance_settles() {
    let (storage, _published) = scene(RESIDENTS);
    assert_eq!(
        obligations(&storage),
        (RESIDENTS, 0, 0),
        "premise: the volume holds residents, no retired slot and no pending mark"
    );
    let mut reclaims = 0;
    let mut settled = false;
    for call in 0..50 {
        let report = match storage.maintain(&mut WorkBudget::new(GENEROUS)) {
            Ok(Maintained::Open(report)) => report,
            other => panic!("premise: call {call} is an open maintenance call, got {other:?}"),
        };
        if report.reclaim.ran {
            reclaims += 1;
            assert!(
                report.reclaim.done && report.reclaim.visited == 0,
                "call {call}: Reclaim on a clean volume visits nothing and leaves no work, got {report:?}"
            );
            assert_eq!(
                report.reclaimed_bytes, 0,
                "call {call}: Reclaim on a clean volume returns nothing"
            );
        }
        assert_eq!(
            (report.evicted, report.expired),
            (0, 0),
            "premise: call {call}: maintenance removes no resident of this volume"
        );
        if !report.more_work {
            settled = true;
            break;
        }
    }
    assert!(reclaims > 0, "premise: a funded call ran the Reclaim stage");
    assert!(
        settled,
        "funded maintenance calls on a clean volume reach more_work == false"
    );
    assert_eq!(
        obligations(&storage),
        (RESIDENTS, 0, 0),
        "premise: maintenance left the residents and created no obligation"
    );
    let (report, budget) = serve(&storage, GENEROUS);
    judge_idle(&report, &budget, GENEROUS, "after maintenance");
}

/// The flag follows the obligation: false while the volume is clean, true once one object is retired, and false
/// again once that slot has been returned.
#[test]
fn pending_turns_true_with_a_retired_object_and_false_again_once_it_is_returned() {
    let (storage, published) = scene(RESIDENTS);
    let (report, budget) = serve(&storage, GENEROUS);
    judge_idle(&report, &budget, GENEROUS, "before the retirement");

    let (k, id) = published[1];
    remove(&storage, &k, id);
    let (resident, retired, marks) = obligations(&storage);
    assert_eq!(
        resident,
        RESIDENTS - 1,
        "premise: the removal took one resident"
    );
    assert!(
        retired + marks >= 1,
        "premise: the removed object awaits return as a retired slot or a parked mark"
    );
    let (report, _) = serve(&storage, GENEROUS);
    assert!(
        report.pending,
        "a call that found a retired slot or a parked mark reports pending == true, got {report:?}"
    );

    // Certification past the retirement's era lets service release the anchor and return the slot.
    let mut returned = 0;
    for _ in 0..8 {
        let certify = storage
            .certify(&mut WorkBudget::new(GENEROUS))
            .expect("premise: a funded certification call runs");
        let (report, _) = serve(&storage, GENEROUS);
        returned += report.serviced;
        if obligations(&storage) == (RESIDENTS - 1, 0, 0) {
            break;
        }
        assert!(
            report.pending,
            "while the retired slot remains, each call found it pending, got {report:?} after {certify:?}"
        );
    }
    assert_eq!(
        (returned, obligations(&storage)),
        (1, (RESIDENTS - 1, 0, 0)),
        "premise: service returned the one retired slot and the volume is clean again"
    );
    let (report, budget) = serve(&storage, GENEROUS);
    judge_idle(&report, &budget, GENEROUS, "after the return");
}

/// The control that walks: with one object retired, a call at the service minimum examines the table, so the
/// idle cost of the clean volume is not the cost of every call.
#[test]
fn a_volume_with_a_retired_object_costs_more_than_the_controls() {
    let (storage, published) = scene(RESIDENTS);
    let (k, id) = published[0];
    remove(&storage, &k, id);
    let (_, retired, marks) = obligations(&storage);
    assert!(
        retired + marks >= 1,
        "premise: the removed object awaits return as a retired slot or a parked mark"
    );
    let minimum = storage.service_minimum();
    let (report, budget) = serve(&storage, minimum);
    assert!(
        report.pending,
        "a call that found an obligation reports pending == true, got {report:?}"
    );
    assert!(
        report.probes > 0 && budget.remaining() < minimum - SERVICE_CONTROLS,
        "a call with an obligation pays for the pass beyond its controls, got {report:?}"
    );
}
