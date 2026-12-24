//! Within one `Storage::maintain` call, Headroom stops selecting victims when the volume meets its watermarks.

use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

use super::allocation::AllocationId;
use super::attempt_tests::invalidate;
use super::budget::{BudgetDimension, WorkBudget};
use super::evict::{Commit, OBSERVE_COMMIT, SELECT_MIN};
use super::lookup_tests::{key, lookup, publish};
use super::maintain::{MaintainReport, MaintainStage, RemovedMember};
use super::maintain_tests::{fill_big, ready, storage_arena, storage_with};
use super::owner::Storage;
use super::publish_tests::RETRIES;
use super::test_platform::TestPlatform;
use super::volume::VolumeWatermarks;
use super::{LookupError, Maintained};
use crate::index::HASH_CHARGE;

/// The unit watermark of [`ready`]'s 16-unit volume: fifteen one-unit members leave one unit free, five units below `LOW`.
const LOW: u64 = 6;

fn generous() -> WorkBudget {
    WorkBudget::new(1 << 16)
}

fn open(storage: &Storage<TestPlatform>, budget: &mut WorkBudget) -> MaintainReport {
    match storage.maintain(budget) {
        Ok(Maintained::Open(report)) => report,
        other => panic!("expected an open report, got {other:?}"),
    }
}

fn settled(report: &MaintainReport) -> (u64, u64) {
    let domain = report.domain.expect("the stage read the domain");
    (
        domain.placeable_units.saturating_sub(domain.escrow_units) + domain.in_flight_units,
        domain.low_units,
    )
}

#[test]
fn one_call_takes_every_victim_the_watermark_lacks_and_reports_each_in_order() {
    let storage = ready(LOW);
    let published: Vec<(u8, AllocationId)> = (1..=15)
        .map(|n| (n, publish(&storage, key(n), u64::MAX, &[n; 100])))
        .collect();
    let (mut seen, mut count) = ([None; 8], 0);
    let mut report = MaintainReport::default();
    let maintained = storage.maintain_into(&mut generous(), &mut report, |member| {
        seen[count] = Some(member);
        count += 1;
    });
    assert_eq!(maintained, Ok(None));
    let expected: Vec<_> = (published[..5].iter())
        .map(|&(n, allocation)| RemovedMember {
            fingerprint: storage.route(&key(n)).unwrap().fingerprint(),
            allocation,
        })
        .collect();
    assert_eq!(
        seen[..count].iter().flatten().copied().collect::<Vec<_>>(),
        expected,
        "the sink receives the five oldest members, oldest first"
    );
    assert_eq!(
        (report.evicted, report.headroom.visited, settled(&report)),
        (5, 5, (LOW, LOW)),
        "the sixth step read the watermark met and visited no member: {report:?}"
    );
    assert!(
        report.headroom.done && report.more_work,
        "the victims' returns are work for later calls: {report:?}"
    );
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (
            domain.members,
            domain.in_flight,
            domain.in_flight_units,
            domain.retired_units
        ),
        (10, 5, 5, 5),
        "each victim's retirement is recorded and in flight: {domain:?}"
    );
    for &(_, allocation) in &published[..5] {
        assert_eq!(
            storage.slot_state(allocation.slot()).unwrap().0,
            super::tables::SlotState::Retired
        );
    }
    let mut reader = storage.register().unwrap();
    for &(n, _) in &published {
        let found = lookup(&mut reader, &key(n), RETRIES).map(drop);
        let gone = matches!(found, Err(LookupError::Missing));
        assert_eq!(gone, n <= 5, "key {n}: {found:?}");
    }
    drop(reader);
    let mut later = 0;
    for _ in 0..8 {
        later += open(&storage, &mut generous()).evicted;
    }
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (
            later,
            domain.free_units,
            domain.in_flight,
            domain.retired_units
        ),
        (0, LOW, 0, 0),
        "every victim's unit is back and no later call evicts: {domain:?}"
    );
}

type Leaked = &'static Storage<TestPlatform>;

type Act = fn(Leaked);

thread_local! {
    static BEHIND: Cell<Option<(Leaked, Act)>> = const { Cell::new(None) };
    static EVICTIONS: Cell<usize> = const { Cell::new(0) };
    static HOLDER: RefCell<Option<(Sender<()>, JoinHandle<()>)>> = const { RefCell::new(None) };
}

fn behind_the_second(_: AllocationId, commit: Option<Commit>) {
    if !matches!(commit, Some(Commit::Evicted { .. })) {
        return;
    }
    EVICTIONS.set(EVICTIONS.get() + 1);
    if EVICTIONS.get() == 2
        && let Some((storage, act)) = BEHIND.take()
    {
        act(storage);
    }
}

fn ended_by(act: Act) -> (Leaked, MaintainReport) {
    let storage: Leaked = Box::leak(Box::new(ready(LOW)));
    fill_big(storage);
    EVICTIONS.set(0);
    BEHIND.set(Some((storage, act)));
    OBSERVE_COMMIT.with(|cell| cell.set(Some(behind_the_second)));
    let report = open(storage, &mut generous());
    OBSERVE_COMMIT.with(|cell| cell.set(None));
    assert_eq!(EVICTIONS.get(), report.evicted);
    (storage, report)
}

fn hold_pool_gate(storage: &'static Storage<TestPlatform>) {
    let (held, wait) = channel();
    let (release, released) = channel::<()>();
    let holder = std::thread::spawn(move || {
        let guard = storage.live_pool().unwrap().lock().unwrap();
        held.send(()).unwrap();
        let _ = released.recv();
        drop(guard);
    });
    wait.recv().unwrap();
    HOLDER.with(|cell| *cell.borrow_mut() = Some((release, holder)));
}

#[test]
fn a_busy_pool_gate_behind_the_second_victim_ends_the_stage_unfinished() {
    let (storage, report) = ended_by(hold_pool_gate);
    let (release, holder) = HOLDER.with(|cell| cell.borrow_mut().take()).unwrap();
    release.send(()).unwrap();
    holder.join().unwrap();
    assert_eq!(
        (
            report.evicted,
            report.contended,
            report.headroom.done,
            report.more_work
        ),
        (2, 1, false, true),
        "{report:?}"
    );
    assert_eq!(open(storage, &mut generous()).evicted, 3);
}

#[test]
fn a_poisoned_shard_behind_the_second_victim_ends_the_stage_unfinished() {
    let (_, report) = ended_by(|storage| {
        super::attempt_tests::gate(storage)
            .try_lock()
            .unwrap()
            .poison();
    });
    assert_eq!(
        (
            report.evicted,
            report.contended,
            report.headroom.done,
            report.more_work
        ),
        (2, 1, false, true),
        "{report:?}"
    );
}

#[test]
fn a_corrupt_shard_behind_the_second_victim_ends_the_stage_unfinished() {
    let (_, report) = ended_by(|storage| {
        super::attempt_tests::shard_control(storage)
            .visible
            .store(0, Ordering::Relaxed);
    });
    assert_eq!(
        (
            report.evicted,
            report.contended,
            report.headroom.done,
            report.more_work
        ),
        (2, 1, false, true),
        "{report:?}"
    );
}

#[test]
fn held_members_behind_the_second_victim_end_the_stage_blocked() {
    let storage = ready(LOW);
    let keys = fill_big(&storage);
    let mut reader = storage.register().unwrap();
    let leases: Vec<_> = keys[2..]
        .iter()
        .map(|&n| lookup(&mut reader, &key(n), RETRIES).unwrap())
        .collect();
    let report = open(&storage, &mut generous());
    assert_eq!(
        (
            report.evicted,
            report.held,
            report.blocked_by_readers_or_io,
            report.headroom.done,
            report.more_work
        ),
        (2, leases.len(), true, true, true),
        "{report:?}"
    );
    let (credited, low) = settled(&report);
    assert!(
        credited < low,
        "the third step read the volume short: {report:?}"
    );
    drop(leases);
}

#[test]
fn two_calls_with_no_return_between_them_leave_one_unit_of_the_retired_allowance_and_admit_a_fill()
{
    let largest = super::publish_tests::storage_config(40)
        .validate()
        .unwrap()
        .largest_geometry()
        .total_units();
    let allowance = largest.max(3);
    let storage = storage_with(Some(VolumeWatermarks {
        low_units: 10,
        min_free_slots: 1,
        retired_units: allowance,
    }));
    for n in 1..=12 {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
    }
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    let claim = || {
        storage
            .reserve(Some(4), Some(100), &mut generous())
            .map(|owner| owner.cancel().unwrap())
    };
    let report = open(&storage, &mut generous());
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (
            report.evicted as u64,
            domain.retired_units,
            report.headroom.done,
            report.more_work
        ),
        (allowance - 1, allowance - 1, true, true),
        "{report:?}"
    );
    let (credited, low) = settled(&report);
    assert!(
        credited < low,
        "the allowance ended a short stage: {report:?}"
    );
    assert_eq!(claim(), Ok(()));
    let next = open(&storage, &mut generous());
    let domain = storage.domain_report().unwrap();
    let (credited, low) = settled(&next);
    assert!(
        credited < low,
        "premise: the second call reads the volume short: {next:?}"
    );
    assert_eq!(
        claim(),
        Ok(()),
        "a one-unit fill is admitted behind the second call: {next:?}"
    );
    assert_eq!(
        (next.evicted, domain.retired_units),
        (0, allowance - 1),
        "the pinned reader holds every return, so the second call's first step keeps the spare unit: {next:?}"
    );
    drop(protected);
}

#[test]
fn a_retired_charge_past_the_allowance_refuses_the_victim_and_keeps_the_gate() {
    let largest = super::publish_tests::storage_config(40)
        .validate()
        .unwrap()
        .largest_geometry()
        .total_units();
    let storage = storage_with(Some(VolumeWatermarks {
        low_units: 2,
        min_free_slots: 1,
        retired_units: largest,
    }));
    let invalidated = largest as u8 + 1;
    for n in 1..=invalidated + 2 {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
    }
    for n in 1..=invalidated {
        invalidate(&storage, &key(n)).unwrap();
    }
    let before = storage.domain_report().unwrap();
    assert!(
        before.retired_units > before.retired_limit && before.members == 2,
        "premise: invalidation retires past the allowance beside two members: {before:?}"
    );
    let step = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    assert_eq!((step.commit, step.beyond_allowance), (None, true));
    let after = storage
        .domain_report()
        .expect("the step left the pool gate unpoisoned");
    assert_eq!(
        (after.members, after.retired_units),
        (before.members, before.retired_units)
    );
}

#[test]
fn the_least_budget_takes_one_victim_or_none_and_reads_budget_exhausted() {
    for start in MaintainStage::ALL {
        let storage = ready(LOW);
        fill_big(&storage);
        storage
            .maintain
            .stage
            .store(start as usize, Ordering::Relaxed);
        let minimum = storage.maintain_minimum();
        let report = open(&storage, &mut WorkBudget::new(minimum));
        assert!(
            report.evicted <= 1 && report.budget_exhausted && report.more_work,
            "{start:?}: {report:?}"
        );
        if start == MaintainStage::Headroom {
            assert_eq!(
                (report.evicted, report.headroom.done),
                (1, false),
                "the volume stays four units short behind the one victim the minimum funds: {report:?}"
            );
        }
    }
}

#[test]
fn a_call_at_4096_steps_takes_its_most_victims_within_the_budget_bound_and_allocates_nothing() {
    const WORK: usize = 1 << 12;
    let (units, slots) = (600, 640);
    let marks = VolumeWatermarks {
        low_units: 590,
        min_free_slots: 1,
        retired_units: u64::MAX,
    };
    let body_cap = super::publish_tests::storage_config(slots).body_cap;
    let mut storage = storage_arena(units, Some(marks), body_cap, 1, 0, slots);
    storage.install_hasher(crate::index::KeyHasher::with_key_pair(
        0x5eed_0695,
        0x5eed_4096,
    ));
    let mut members = 0u32;
    while storage.pool_report().unwrap().ledger.unwrap().raw.free != crate::storage::IO_UNIT {
        members += 1;
        let mut name = [0u8; 32];
        name[..4].copy_from_slice(&members.to_le_bytes());
        publish(&storage, name, u64::MAX, &[7; 100]);
    }
    assert_eq!(
        members, 599,
        "premise: one-unit members fill the volume beside its reserve"
    );
    let stage = storage.stage_minima()[MaintainStage::Headroom as usize];
    let mut budget = WorkBudget::new(WORK);
    let mut report = MaintainReport::default();
    let mut sunk = 0;
    let before = crate::instrument::allocations();
    let maintained = storage.maintain_into(&mut budget, &mut report, |_| sunk += 1);
    let allocated = crate::instrument::allocations() - before;
    assert_eq!((maintained, allocated), (Ok(None), 0));
    let least = 1 + SELECT_MIN + HASH_CHARGE + 1;
    let bound = (WORK - 1 - stage) / least + 1;
    assert!(
        report.evicted > 1 && report.evicted <= bound && sunk == report.evicted,
        "{} victims against a bound of {bound}: {report:?}",
        report.evicted
    );
    assert_eq!(
        (
            report.started_in,
            report.budget_exhausted,
            report.stopped_by
        ),
        (MaintainStage::Fills, true, Some(BudgetDimension::Cpu)),
        "Headroom is the call's last stage, so the stop is its own: {report:?}"
    );
    assert!(
        !report.headroom.done && report.more_work && budget.remaining() < stage,
        "the budget ended the stage with the volume short: {report:?}"
    );
}

#[test]
fn a_close_behind_the_second_victim_ends_the_stage_and_the_next_call_delegates() {
    let (storage, report) = ended_by(|storage| storage.close());
    assert_eq!(
        (
            report.evicted,
            report.headroom.done,
            report.more_work,
            report.budget_exhausted
        ),
        (2, false, true, false),
        "{report:?}"
    );
    assert_eq!(storage.domain_report().unwrap().members, 13);
    assert!(matches!(
        storage.maintain(&mut generous()),
        Ok(Maintained::Closed(_))
    ));
}

#[test]
fn a_parked_retirement_ends_the_stage_behind_its_victim() {
    let storage: Leaked = Box::leak(Box::new(ready(LOW)));
    fill_big(storage);
    let holder = super::evict_tests::hold_pool_gate_during_commit(storage);
    let report = open(storage, &mut generous());
    let pending = storage.live_pool().unwrap().pending_mark().is_pending();
    super::evict_tests::release_holder(holder);
    assert!(
        pending,
        "premise: the retirement parked behind the held gate"
    );
    assert_eq!(
        (
            report.evicted,
            report.contended,
            report.headroom.done,
            report.more_work
        ),
        (1, 0, true, true),
        "a repeat behind the parked victim would meet the held gate: {report:?}"
    );
}
