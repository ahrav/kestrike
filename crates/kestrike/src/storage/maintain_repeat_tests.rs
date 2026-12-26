//! Within one `Storage::maintain` call, Headroom stops selecting victims when the volume meets its watermarks.

use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

use super::allocation::AllocationId;
use super::attempt_tests::invalidate;
use super::budget::{BudgetDimension, WorkBudget};
use super::checkpoint::SuffixLimits;
use super::config::StorageConfig;
use super::evict::{Commit, OBSERVE_COMMIT, SELECT_MIN};
use super::lookup_tests::{key, lookup, publish, replace};
use super::maintain::{DomainReport, MaintainReport, MaintainStage, RemovedMember};
use super::maintain_tests::{fill_big, ready, storage_arena, storage_with};
use super::owner::Storage;
use super::owner_fixture::{PUTS, Shape, sequence_storage_for_puts, sequence_storage_retiring};
use super::publication::FillPublishError;
use super::publication_tests::{DEADLINE, filled};
use super::publish_tests::{PAGE, RETRIES, TRIES, index_config, storage_config, storage_from};
use super::record::Crc32c;
use super::remove::InvalidateError;
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;
use super::volume::VolumeWatermarks;
use super::volume_fixture::{Device, arena_with};
use super::{LookupError, Maintained};
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix, slot_units};
use crate::index::{HASH_CHARGE, IndexConfig, KeyHasher, ShardIndex};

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

fn held_by_a_thread<G>(take: impl FnOnce() -> G + Send + 'static) {
    let (held, wait) = channel();
    let (release, released) = channel::<()>();
    let holder = std::thread::spawn(move || {
        let guard = take();
        held.send(()).unwrap();
        let _ = released.recv();
        drop(guard);
    });
    wait.recv().unwrap();
    HOLDER.with(|cell| *cell.borrow_mut() = Some((release, holder)));
}

fn hold_pool_gate(storage: &'static Storage<TestPlatform>) {
    held_by_a_thread(move || storage.live_pool().unwrap().lock().unwrap());
}

fn hold_capture_mutex(storage: &'static Storage<TestPlatform>) {
    assert_eq!(
        storage.capture_lost(),
        0,
        "the read of the suffix queue behind the first victim landed and raised nothing"
    );
    held_by_a_thread(move || storage.live_pool().unwrap().capture_lock().unwrap());
}

fn release_holder() {
    let (release, holder) = HOLDER.with(|cell| cell.borrow_mut().take()).unwrap();
    release.send(()).unwrap();
    holder.join().unwrap();
}

#[test]
fn a_busy_pool_gate_behind_the_second_victim_ends_the_stage_unfinished() {
    let (storage, report) = ended_by(hold_pool_gate);
    release_holder();
    assert_eq!(
        storage.capture_lost(),
        0,
        "a busy pool gate is no lost try of the capture mutex"
    );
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
fn a_busy_capture_mutex_behind_the_second_victim_ends_the_stage_with_no_third_selection() {
    let (storage, report) = ended_by(hold_capture_mutex);
    release_holder();
    assert_eq!(
        storage.capture_lost(),
        1,
        "the stage's read of the suffix queue is the call's one try of the held capture mutex, in the pool's count"
    );
    assert_eq!(
        (
            report.evicted,
            report.contended,
            report.headroom.visited,
            report.headroom.done,
            report.more_work
        ),
        (2, 1, 2, false, true),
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
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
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
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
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

/// A published object and a reservation at the 64-byte metadata cap each charge 3 units at this body size.
const CAPPED_BODY: usize = 12_000;

/// Twelve objects of 3 units leave 16 of the 52 units free.
const TWELVE: Shape = Shape {
    units: 52,
    slots: 16,
};

/// The reader's pin keeps the overwritten version retired through maintenance, the domain report, and the reservation attempt.
fn beside_a_pinned_overwrite(
    storage: &Storage<TestPlatform>,
) -> (MaintainReport, DomainReport, Result<(), ReserveError>) {
    for n in 1..=12 {
        publish(storage, key(n), u64::MAX, &[n; CAPPED_BODY]);
    }
    let mut reader = storage.register().unwrap();
    let pin = reader.enter().unwrap();
    replace(storage, key(12), u64::MAX, &[13; CAPPED_BODY]);
    let report = open(storage, &mut generous());
    let domain = storage.domain_report().unwrap();
    let claim = storage
        .reserve(Some(64), Some(CAPPED_BODY), &mut generous())
        .map(|owner| owner.cancel().unwrap());
    drop(pin);
    (report, domain, claim)
}

/// The pinned version and the victim each charge 3 units. A 6-unit retired limit blocks eviction because the victim would fill the limit. A 7-unit limit permits one eviction, after which storage admits a 3-unit reservation.
#[test]
fn two_charges_and_a_unit_take_a_largest_victim_beside_a_pinned_overwritten_largest_object() {
    let limits = (4, PUTS, PUTS as usize);
    let two_charges = sequence_storage_retiring(CAPPED_BODY, TWELVE, limits, (2, 0));
    let (report, domain, _) = beside_a_pinned_overwrite(&two_charges);
    assert_eq!(
        (
            report.evicted,
            domain.retired_units,
            domain.retired_limit,
            settled(&report)
        ),
        (0, 3, 6, (12, 13)),
        "control: 12 placeable units against 1 + 2 * 3 + 6, and 3 retired units of 6: {report:?}"
    );
    let storage = sequence_storage_for_puts(CAPPED_BODY, TWELVE, limits);
    let (report, domain, claim) = beside_a_pinned_overwrite(&storage);
    assert_eq!(
        (report.evicted, settled(&report)),
        (1, (15, 14)),
        "12 placeable units and the victim's 3 in flight against 1 + 2 * 3 + 7: {report:?}"
    );
    assert_eq!(
        (domain.retired_units, domain.retired_limit, claim),
        (6, 7, Ok(())),
        "two charges of 3 units are retired of 2 * 3 + 1, and the reservation is admitted: {domain:?}"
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
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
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

const POOL: usize = 640;

const QUEUE: usize = 8;

fn wide() -> Layout {
    let per_slot = slot_units(POOL as u64) as u32;
    Layout {
        units: FIRST_SLOT_UNIT + 3 * u64::from(per_slot) + 16,
        slots: 3,
        slot_units: per_slot,
        entries: POOL as u32,
    }
}

fn recording(layout: &Layout, marks: VolumeWatermarks) -> Storage<TestPlatform> {
    let fills = [8usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&[POOL], (1, 1), 1)
    };
    let mut volume =
        crate::storage::test_volume_with(600 * crate::storage::IO_UNIT, layout.units, POOL);
    volume.maintenance = Some(marks);
    let config = StorageConfig {
        lease_limit: 64,
        volume,
        ..storage_config(POOL)
    };
    let mut storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.install_hasher(KeyHasher::with_key_pair(0x5eed_0695, 0x5eed_4096));
    storage.platform.ticks(&[Some(1)]);
    storage
}

fn named(n: u32) -> [u8; 32] {
    let mut name = [0u8; 32];
    name[..4].copy_from_slice(&n.to_le_bytes());
    name
}

#[test]
fn a_batch_behind_a_large_shortage_leaves_half_the_suffix_queue_to_finished_fills_and_an_invalidation()
 {
    const FINISHED: u32 = 4;
    let layout = wide();
    let storage = recording(
        &layout,
        VolumeWatermarks {
            low_units: 590,
            min_free_slots: 1,
            retired_units: u64::MAX,
            apart_units: u64::MAX,
            read_units: 0,
            spare_rights: 0,
        },
    );
    let buffers = arena_with(4, 9);
    let mut dev = Device::laid_out(&storage, &buffers, layout);
    let free_units =
        || storage.pool_report().unwrap().ledger.unwrap().raw.free / crate::storage::IO_UNIT;
    let mut members = 0u32;
    while free_units() > 1 + FINISHED as usize {
        members += 1;
        let fill = filled(&storage, &mut dev, &named(members), &[7; 40]);
        drop(
            fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut generous())
                .unwrap(),
        );
        storage
            .service_fills(ShardIndex(0), TRIES, &mut generous())
            .unwrap();
    }
    assert_eq!(
        members, 595,
        "premise: one-unit members fill the volume beside its reserve and the four uploads"
    );
    let finished: Vec<_> = (1..=FINISHED)
        .map(|n| filled(&storage, &mut dev, &named(1 << 20 | n), &[9; 40]))
        .collect();
    let (shard, session) = dev.pair();
    let limits = SuffixLimits {
        flush_ns: 0,
        queue_blocks: QUEUE,
        oldest_ns: 1 << 40,
        uncertified: 16,
    };
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let opened =
        storage.with_suffix(|log| log.open((Crc32c::detect(), shard), (limits, &layout), own, 0));
    assert_eq!(opened, Ok(true), "premise: the tenure's suffix log opens");
    let mut reports = Vec::new();
    let mut published = Vec::new();
    for fill in finished {
        reports.push(open(&storage, &mut generous()));
        let outcome = fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut generous());
        published.push(outcome.map(drop));
    }
    let calls: Vec<_> = (reports.iter())
        .map(|report| (report.evicted, report.suffix_refused))
        .collect();
    let invalidated = invalidate(&storage, &named(members)).map(|ended| ended.removed.is_some());
    let none: Result<(), FillPublishError> = Ok(());
    let admitted: Result<bool, InvalidateError> = Ok(true);
    assert_eq!(
        (published, invalidated),
        (vec![none; FINISHED as usize], admitted),
        "no block became durable, and each finished fill and the invalidation still found room for its record: {calls:?}"
    );
    let backlog = storage.suffix_backlog().expect("the log is open");
    assert_eq!(
        (backlog.blocks, backlog.limit),
        (QUEUE as u64 / 2, QUEUE as u64),
        "the removal records stop at half of the queue: {calls:?}"
    );
    assert!(
        calls[0].0 > 1 && calls[1..].iter().all(|call| call.0 == 1),
        "the first call repeats up to the queue's half, and each later call takes its first step's victim: {calls:?}"
    );
    assert!(
        calls.iter().all(|call| call.1 == 0),
        "no removal record is refused: {calls:?}"
    );
    let first = &reports[0];
    let (credited, low) = settled(first);
    assert!(
        credited < low && !first.budget_exhausted,
        "premise: the first call ends short of its watermark with budget left: {first:?}"
    );
    assert!(
        first.headroom.done && first.more_work,
        "a stage the queue ends is done with work left, as a call's one eviction is: {first:?}"
    );
}
