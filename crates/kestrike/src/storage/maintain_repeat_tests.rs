//! Within one `Storage::maintain` call, Headroom stops selecting victims when the volume meets its watermarks.

use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

use super::allocation::AllocationId;
use super::attempt_tests::invalidate;
use super::budget::{BudgetDimension, WorkBudget, WorkKind};
use super::checkpoint::SuffixLimits;
use super::config::StorageConfig;
use super::evict::{Commit, INTERPOSE_BEFORE_COMMIT, OBSERVE_COMMIT, SELECT_MIN, SELECT_PER_VISIT};
use super::gate::GateError;
use super::lookup_tests::{key, lookup, publish, replace};
use super::maintain::{DomainReport, MaintainReport, MaintainStage, RemovedMember};
use super::maintain_tests::{behind_wide, claim_big, fill_big, ready, storage_arena, storage_with};
use super::owner::Storage;
use super::owner_fixture::{PUTS, Shape, sequence_storage_for_puts, sequence_storage_retiring};
use super::policy_tests::hand;
use super::publication::FillPublishError;
use super::publication_tests::{DEADLINE, filled};
use super::publish_tests::{PAGE, RETRIES, TRIES, index_config, storage_config, storage_from};
use super::record::Crc32c;
use super::remove::InvalidateError;
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;
use super::volume::VolumeWatermarks;
use super::volume_fixture::{Device, arena_with};
use super::word::VISITED;
use super::{ExtentLease, LookupError, Maintained, Registration};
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

const WIDE: u8 = 200;

struct Leased {
    storage: Leaked,
    members: Vec<u8>,
    leases: Vec<ExtentLease<'static, TestPlatform>>,
    reader: Registration<'static, TestPlatform>,
}

fn wide_at_the_hand(allowance: u64, leased: usize) -> Leased {
    let (storage, keys) = behind_wide(4, allowance);
    let storage: Leaked = Box::leak(Box::new(storage));
    let mut reader = storage.register().unwrap();
    let (members, retired) = keys.split_at(keys.len() - leased);
    let leases = (retired.iter())
        .map(|&n| {
            let lease = lookup(&mut reader, &key(n), RETRIES).unwrap();
            invalidate(storage, &key(n)).unwrap();
            lease
        })
        .collect();
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (
            domain.free_units,
            domain.retired_units,
            domain.retired_limit,
            domain.members
        ),
        (1, leased as u64, allowance, 1 + members.len()),
        "premise: one unit is free, and the leases hold their members' units retired: {domain:?}"
    );
    Leased {
        storage,
        members: members.to_vec(),
        leases,
        reader,
    }
}

fn fingerprint(storage: &Storage<TestPlatform>, n: u8) -> u64 {
    storage.route(&key(n)).unwrap().fingerprint()
}

fn removals(
    storage: &Storage<TestPlatform>,
    budget: &mut WorkBudget,
) -> (MaintainReport, Vec<u64>) {
    let mut report = MaintainReport::default();
    let mut removed = Vec::new();
    let maintained = storage.maintain_into(budget, &mut report, |member| {
        removed.push(member.fingerprint);
    });
    assert_eq!(maintained, Ok(None));
    (report, removed)
}

fn oldest_first(storage: &Storage<TestPlatform>) -> Vec<usize> {
    let mut access = storage.live_pool().unwrap().lock().unwrap();
    let mut tables = access.tables();
    let mut members = tables.queue().members();
    members.reverse();
    members
}

#[test]
fn one_unit_members_behind_a_wide_member_the_allowance_refuses_are_taken_and_a_fill_is_admitted_under_the_lease()
 {
    for (allowance, leased) in [(3, 1), (5, 3)] {
        let scene = wide_at_the_hand(allowance, leased);
        let storage = scene.storage;
        let wide = fingerprint(storage, WIDE);
        let mut calls = Vec::new();
        for _ in 0..10 {
            let (report, removed) = removals(storage, &mut generous());
            assert!(
                !removed.contains(&wide),
                "allowance {allowance}: the lease leaves one unit of room, and the wide member holds two"
            );
            calls.push((report.evicted, claim_big(storage)));
        }
        let mut expected = vec![(1, Err(ReserveError::CleanReserve))];
        expected.extend([(1, Ok(())); 3]);
        expected.extend([(0, Ok(())); 6]);
        assert_eq!(
            calls, expected,
            "allowance {allowance}: each of the first four calls takes the oldest one-unit member, whose unit \
             the next call returns, and the fifth reads four free units in one run against the watermark of 4"
        );
        let domain = storage.domain_report().unwrap();
        assert_eq!(
            (
                domain.free_units,
                domain.retired_units,
                domain.in_flight,
                domain.members
            ),
            (5, leased as u64, 0, 1 + scene.members.len() - 4),
            "allowance {allowance}: {domain:?}"
        );
        let mut reader = storage.register().unwrap();
        let kept = lookup(&mut reader, &key(WIDE), RETRIES).map(drop);
        assert_eq!(kept, Ok(()), "the wide member stays resident");
        drop(scene.leases);
        drop(scene.reader);
    }
}

#[test]
fn a_wide_member_the_allowance_refused_is_the_first_victim_once_the_retired_units_return() {
    let scene = wide_at_the_hand(3, 1);
    let storage = scene.storage;
    let (wide, behind) = (oldest_first(storage)[0], scene.members[0]);
    let (_, removed) = removals(storage, &mut generous());
    assert_eq!(
        (removed, hand(storage)),
        (vec![fingerprint(storage, behind)], wide as u32),
        "under the lease the call passes the wide member over, takes the one-unit member behind it, and \
         rests the hand on the wide member"
    );
    drop(scene.leases);
    drop(scene.reader);
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        removed,
        vec![fingerprint(storage, WIDE)],
        "both retired units returned ahead of the stage, so the two-unit member fits the allowance of 3 and \
         its units in flight meet the watermark: {report:?}"
    );
}

#[test]
fn a_search_the_budget_ends_leaves_the_hand_where_it_stopped_and_the_next_step_takes_that_member() {
    let scene = wide_at_the_hand(3, 1);
    let storage = scene.storage;
    let oldest = oldest_first(storage);
    let one_visit = SELECT_MIN + storage.commit_bundle();
    let step = storage
        .evict_step(&mut WorkBudget::new(one_visit), |_, _| true)
        .unwrap();
    assert_eq!(
        (
            step.visited,
            step.passed_over,
            step.commit,
            step.budget_exhausted,
            step.beyond_allowance
        ),
        (1, 1, None, true, false),
        "the step's one funded visit reads the wide member, which the allowance refuses"
    );
    assert_eq!(
        hand(storage),
        oldest[1] as u32,
        "the hand stays on the member the search stopped at"
    );
    let step = storage
        .evict_step(&mut WorkBudget::new(one_visit), |_, _| true)
        .unwrap();
    assert!(
        matches!(step.commit, Some(Commit::Evicted { victim, .. }) if victim.slot_index() == oldest[1]),
        "the next step's one visit takes the one-unit member at the hand: {step:?}"
    );
    let scene = wide_at_the_hand(3, 1);
    let storage = scene.storage;
    storage
        .maintain
        .stage
        .store(MaintainStage::Headroom as usize, Ordering::Relaxed);
    let minimum = storage.maintain_minimum();
    let report = open(storage, &mut WorkBudget::new(minimum));
    assert_eq!(
        (
            report.started_in,
            report.headroom.visited,
            report.evicted,
            report.headroom.done,
            report.beyond_allowance,
            report.more_work
        ),
        (MaintainStage::Headroom, 1, 0, false, false, true),
        "a call at the minimum funds one visit, and its stage ends unfinished with work left: {report:?}"
    );
}

#[test]
fn a_queue_refused_with_no_room_costs_each_call_one_visit_and_names_the_allowance() {
    let scene = wide_at_the_hand(3, 2);
    let storage = scene.storage;
    let wide = oldest_first(storage)[0];
    for call in 0..3 {
        let report = open(storage, &mut generous());
        assert_eq!(
            (
                report.evicted,
                report.headroom.visited,
                report.beyond_allowance,
                report.headroom.done,
                report.blocked_by_readers_or_io,
                report.contended,
                report.clock_unavailable
            ),
            (0, 1, true, true, false, 0, false),
            "call {call}: two retired units of 3 leave no room, so the step prices its first candidate \
             alone: {report:?}"
        );
        assert_eq!(hand(storage), wide as u32, "call {call}");
        assert_eq!(
            report.more_work,
            call == 0,
            "call {call}: the first call certifies the two invalidations, and a later one leaves no work: \
             {report:?}"
        );
    }
}

#[test]
fn a_leased_member_behind_a_passed_over_member_stays_and_the_next_free_member_is_the_victim() {
    let mut scene = wide_at_the_hand(3, 1);
    let storage = scene.storage;
    let held = lookup(&mut scene.reader, &key(scene.members[0]), RETRIES).unwrap();
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        removed,
        vec![fingerprint(storage, scene.members[1])],
        "{report:?}"
    );
    assert!(report.held >= 1, "{report:?}");
    let mut reader = storage.register().unwrap();
    for n in [WIDE, scene.members[0]] {
        assert_eq!(lookup(&mut reader, &key(n), RETRIES).map(drop), Ok(()));
    }
    drop(held);
}

thread_local! {
    static REFUSING: Cell<Option<Leaked>> = const { Cell::new(None) };
}

#[test]
fn a_commit_a_poisoned_shard_refuses_behind_a_passed_over_member_leaves_the_hand_past_its_candidate()
 {
    let scene = wide_at_the_hand(3, 1);
    let storage = scene.storage;
    let oldest = oldest_first(storage);
    REFUSING.set(Some(storage));
    INTERPOSE_BEFORE_COMMIT.with(|hook| {
        hook.set(Some(|| {
            let storage = REFUSING.take().unwrap();
            super::attempt_tests::gate(storage)
                .try_lock()
                .unwrap()
                .poison();
        }))
    });
    let step = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    assert_eq!(
        (
            step.commit,
            step.passed_over,
            step.visited,
            step.beyond_allowance,
            step.units
        ),
        (Some(Commit::Poisoned), 1, 2, false, 1),
        "the step passes the wide member over and its shard refuses the member behind it"
    );
    assert_eq!(
        hand(storage),
        oldest[2] as u32,
        "the hand rests past the refused candidate, so the next step tries another member"
    );
    let domain = storage.domain_report().unwrap();
    assert_eq!(domain.members, oldest.len(), "{domain:?}");
}

#[test]
fn a_poisoned_capture_mutex_behind_the_second_victim_counts_with_contended_and_the_stage_goes_on() {
    let (_, report) = ended_by(|storage| {
        let poisoned = std::panic::catch_unwind(|| {
            let _guard = storage.live_pool().unwrap().capture_lock().unwrap();
            panic!("a holder of the capture mutex panics");
        });
        assert!(poisoned.is_err());
    });
    assert_eq!(
        (report.evicted, report.contended, report.headroom.done),
        (5, 4, true),
        "the stage reads the mutex behind each victim, and victims 2 to 5 find it poisoned: {report:?}"
    );
}

#[test]
fn a_read_member_the_allowance_refuses_keeps_its_visited_bit_and_one_that_fits_is_cleared_and_taken_by_the_next_call()
 {
    let marks = VolumeWatermarks {
        low_units: 4,
        min_free_slots: 1,
        retired_units: 3,
    };
    let two_units = crate::storage::IO_UNIT + 1;
    let storage = &storage_arena(16, Some(marks), two_units, 1, 0, 40);
    publish(storage, key(WIDE), u64::MAX, &vec![0; two_units]);
    let second = publish(storage, key(WIDE + 1), u64::MAX, &vec![0; two_units]).slot_index();
    let keys = fill_big(storage);
    let mut reader = storage.register().unwrap();
    for n in [WIDE + 1, keys[0]] {
        drop(lookup(&mut reader, &key(n), RETRIES).unwrap());
    }
    let newest = *keys.last().unwrap();
    let lease = lookup(&mut reader, &key(newest), RETRIES).unwrap();
    invalidate(storage, &key(newest)).unwrap();
    let read = |slot: usize| {
        let word = storage.live_pool().unwrap().records()[slot]
            .ident
            .load(Ordering::Relaxed);
        word & VISITED != 0
    };
    assert!(
        read(second),
        "premise: a lookup marks the second two-unit member"
    );
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        removed,
        vec![fingerprint(storage, keys[1])],
        "one unit of room beside the leased unit: the pass retains both two-unit members, clears the read \
         one-unit member and takes the unread one behind it: {report:?}"
    );
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        removed,
        vec![fingerprint(storage, keys[0])],
        "the next call takes the one-unit member whose bit the pass cleared: {report:?}"
    );
    assert!(
        read(second),
        "the two-unit member the allowance refuses keeps its visited bit through both calls"
    );
    drop(lease);
}

fn two_unit_members_alone() -> Leased {
    let marks = VolumeWatermarks {
        low_units: 4,
        min_free_slots: 1,
        retired_units: 4,
    };
    let two_units = crate::storage::IO_UNIT + 1;
    let storage: Leaked = Box::leak(Box::new(storage_arena(
        16,
        Some(marks),
        two_units,
        1,
        0,
        40,
    )));
    let keys: Vec<u8> = (WIDE..WIDE + 7).collect();
    for &n in &keys {
        publish(storage, key(n), u64::MAX, &vec![0; two_units]);
    }
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(keys[6]), RETRIES).unwrap();
    invalidate(storage, &key(keys[6])).unwrap();
    Leased {
        storage,
        members: keys[..6].to_vec(),
        leases: vec![lease],
        reader,
    }
}

#[test]
fn a_queue_of_members_wider_than_the_room_costs_each_call_one_pass_and_names_the_allowance() {
    let scene = two_unit_members_alone();
    let storage = scene.storage;
    let wide = oldest_first(storage)[0];
    for call in 0..3 {
        let report = open(storage, &mut generous());
        assert_eq!(
            (
                report.evicted,
                report.headroom.visited,
                report.beyond_allowance,
                report.headroom.done,
                report.contended
            ),
            (0, 6, true, true, 0),
            "call {call}: two retired units of 4 leave one unit of room, and the step visits each of the \
             six two-unit members once: {report:?}"
        );
        assert_eq!(hand(storage), wide as u32, "call {call}");
        assert_eq!(report.more_work, call == 0, "call {call}: {report:?}");
    }
}

#[test]
fn a_pass_the_budget_ends_partway_rests_the_hand_on_its_next_member_and_keeps_the_commit_reserve() {
    let scene = two_unit_members_alone();
    let storage = scene.storage;
    let oldest = oldest_first(storage);
    let bundle = storage.commit_bundle();
    let mut budget = WorkBudget::new(SELECT_MIN + bundle + 12);
    let step = storage.evict_step(&mut budget, |_, _| true).unwrap();
    assert_eq!(
        (
            step.visited,
            step.priced,
            step.passed_over,
            step.commit,
            step.budget_exhausted,
            step.beyond_allowance,
            step.units
        ),
        (3, 2, 3, None, true, false, 0),
        "17 steps above the commit bundle fund the first visit of 5 and two priced visits of 6"
    );
    assert_eq!(
        (budget.remaining(), hand(storage)),
        (bundle, oldest[3] as u32),
        "the step spent its controls, three visits and two comparisons, and the hand rests on the \
         fourth member"
    );
}

#[test]
fn a_step_whose_admission_spends_into_the_commit_reserve_selects_nothing_and_reads_the_budget() {
    let scene = wide_at_the_hand(3, 1);
    let storage = scene.storage;
    let bundle = storage.commit_bundle();
    let before = hand(storage);
    let mut budget = WorkBudget::new(SELECT_MIN + bundle);
    let step = storage
        .evict_step(&mut budget, |_, budget| {
            budget.debit_n(WorkKind::Comparison, bundle).unwrap();
            true
        })
        .unwrap();
    assert_eq!(
        (
            step.visited,
            step.commit,
            step.budget_exhausted,
            budget.remaining(),
            hand(storage)
        ),
        (0, None, true, SELECT_PER_VISIT, before),
        "the admission left one visit's steps and no commit bundle"
    );
}

#[test]
fn a_pass_behind_a_refused_candidate_is_funded_from_the_steps_its_first_visit_leaves() {
    for (extra, taken) in [(5, None), (6, Some(1))] {
        let scene = wide_at_the_hand(3, 1);
        let storage = scene.storage;
        let oldest = oldest_first(storage);
        let bundle = storage.commit_bundle();
        let mut budget = WorkBudget::new(SELECT_MIN + bundle + extra);
        let step = storage.evict_step(&mut budget, |_, _| true).unwrap();
        let victim = match step.commit {
            Some(Commit::Evicted { victim, .. }) => Some(victim.slot_index()),
            _ => None,
        };
        assert_eq!(
            (victim, step.budget_exhausted, step.priced, step.visited),
            (
                taken.map(|at: usize| oldest[at]),
                taken.is_none(),
                usize::from(taken.is_some()),
                1 + usize::from(taken.is_some())
            ),
            "{extra} steps above the first visit: a priced visit costs 6: {step:?}"
        );
        if taken.is_none() {
            assert_eq!(
                (budget.remaining(), hand(storage)),
                (bundle + extra, oldest[1] as u32),
                "the step spent its controls and one visit, and the hand rests behind the wide member"
            );
        }
    }
}

#[test]
fn a_pass_that_clears_a_member_that_fits_leaves_work_and_does_not_name_the_allowance() {
    let mut scene = wide_at_the_hand(3, 1);
    let storage = scene.storage;
    let _ = storage.certify(&mut generous()).unwrap();
    storage.service(&mut generous()).unwrap();
    for &n in &scene.members {
        drop(lookup(&mut scene.reader, &key(n), RETRIES).unwrap());
    }
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        (
            removed,
            report.beyond_allowance,
            report.headroom.done,
            report.more_work
        ),
        (vec![], false, true, true),
        "every one-unit member was read, so the pass clears their bits and takes none: {report:?}"
    );
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        removed,
        vec![fingerprint(storage, scene.members[0])],
        "the next call takes the oldest member the pass cleared: {report:?}"
    );
}

#[test]
fn a_busy_pool_gate_at_the_hand_s_move_past_a_refused_commit_is_counted_and_leaves_work() {
    let scene = wide_at_the_hand(3, 1);
    let storage = scene.storage;
    let oldest = oldest_first(storage);
    super::attempt_tests::gate(storage)
        .try_lock()
        .unwrap()
        .poison();
    for call in 0..2 * oldest.len() + 2 {
        let holder = super::evict_tests::hold_pool_gate_during_commit(storage);
        let report = open(storage, &mut generous());
        super::evict_tests::release_holder(holder);
        assert_eq!(
            (report.evicted, report.contended, report.more_work),
            (0, 2, true),
            "call {call}: the shard refuses the commit and the busy pool gate refuses the hand's move, so \
             the same member is the next call's candidate: {report:?}"
        );
        assert_eq!(hand(storage), oldest[0] as u32, "call {call}");
    }
    let report = open(storage, &mut generous());
    assert_eq!(
        (report.evicted, report.contended, hand(storage)),
        (0, 1, oldest[2] as u32),
        "with the pool gate free the hand moves past the refused candidate: {report:?}"
    );
}
