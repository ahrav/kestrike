//! Within one `Storage::maintain` call, Headroom stops selecting victims when the volume meets its watermarks.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

use super::allocation::AllocationId;
use super::attempt_tests::invalidate;
use super::budget::{BudgetDimension, WorkBudget, WorkKind};
use super::checkpoint::SuffixLimits;
use super::config::StorageConfig;
use super::evict::{Commit, INTERPOSE_BEFORE_COMMIT, OBSERVE_COMMIT, SELECT_MIN, SELECT_PER_VISIT};
use super::evict_tests::{drain, hold_pool_gate_during_commit};
use super::gate::GateError;
use super::lookup_tests::{key, lookup, publish, replace};
use super::maintain::{DomainReport, MaintainReport, MaintainStage, RemovedMember};
use super::maintain_tests::{behind_wide, claim_big, fill_big, ready, storage_arena, storage_with};
use super::owner::Storage;
use super::owner_fixture::{PUTS, Shape, sequence_storage_for_puts, sequence_storage_retiring};
use super::policy::{POLICY_NONE, check_domain};
use super::policy_tests::hand;
use super::publication::FillPublishError;
use super::publication_tests::{DEADLINE, filled};
use super::publish_tests::{PAGE, RETRIES, TRIES, index_config, storage_config, storage_from};
use super::record::Crc32c;
use super::recovery::delta::{Block, Cause, Identity, Record, UNIT_LEN, decode};
use super::remove::InvalidateError;
use super::reserve::ReserveError;
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::volume::VolumeWatermarks;
use super::volume_fixture::{Device, arena_with};
use super::word::VISITED;
use super::{ExtentLease, LookupError, Maintained, Registration, SuffixShort};
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix, slot_units};
use crate::index::{HASH_CHARGE, IndexConfig, KeyHasher, ShardIndex};

/// The unit watermark of [`ready`]'s 16-unit volume: fifteen one-unit members leave one unit free, five units below `LOW`.
const LOW: u64 = 6;

fn generous() -> WorkBudget {
    WorkBudget::new(1 << 16)
}

fn maintained(storage: &Storage<TestPlatform>, budget: &mut WorkBudget) -> MaintainReport {
    match storage.maintain(budget) {
        Ok(Maintained::Open(report)) => report,
        other => panic!("expected an open report, got {other:?}"),
    }
}

fn open(storage: &Storage<TestPlatform>, budget: &mut WorkBudget) -> MaintainReport {
    let report = maintained(storage, budget);
    check_round(storage);
    report
}

/// Behind a whole Headroom round, each member from the tail through `Domain::covered` holds more units than the
/// round's room.
fn check_round(storage: &Storage<TestPlatform>) {
    let live = storage.live_pool().unwrap();
    let mut access = live
        .try_lock()
        .expect("the pool gate is free behind the call");
    let mut tables = access.tables();
    let nodes = tables.queue().nodes();
    let domain = *tables.domain;
    check_domain(&nodes, &domain, |slot| {
        matches!(
            live.gate_state(slot).0,
            SlotState::Resident | SlotState::Retired
        )
    });
    let Some(room) = storage.maintain.allowance.whole() else {
        return;
    };
    if domain.covered == POLICY_NONE {
        return;
    }
    let mut at = domain.tail;
    loop {
        let units = u64::from(tables.held_units(at as usize));
        assert!(
            units > room,
            "member {at} holds {units} units and the round that covers it refused its members at a room of \
             {room}: {domain:?}"
        );
        if at == domain.covered {
            break;
        }
        at = nodes[at as usize].prev;
    }
}

fn settled(report: &MaintainReport) -> (u64, u64) {
    let domain = report.domain.expect("the stage read the domain");
    (
        domain.free_units.saturating_sub(domain.escrow_units) + domain.in_flight_units,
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
    let report = maintained(storage, &mut generous());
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
    let behind = [(); 2].map(|()| open(storage, &mut generous()).evicted);
    assert_eq!(
        behind,
        [2, 1],
        "three free units are half of the mark, so the three victims the mark lacks leave two a call"
    );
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
    let behind = [(); 2].map(|()| open(storage, &mut generous()).evicted);
    assert_eq!(
        behind,
        [2, 1],
        "three free units are half of the mark, so the three victims the mark lacks leave two a call"
    );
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
    let held = storage
        .reserve(Some(4), Some(100), &mut generous())
        .expect("a one-unit claim beside twelve objects");
    let mut reader = storage.register().unwrap();
    let pin = reader.enter().unwrap();
    replace(storage, key(12), u64::MAX, &[13; CAPPED_BODY]);
    let report = open(storage, &mut generous());
    let domain = storage.domain_report().unwrap();
    let claim = storage
        .reserve(Some(64), Some(CAPPED_BODY), &mut generous())
        .map(|owner| owner.cancel().unwrap());
    drop(pin);
    held.cancel().unwrap();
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
        "control: twelve 3-unit objects, a held one-unit claim and the pinned version leave 12 free units of 52 \
         against 1 + 2 * 3 + 6, and 3 retired units of 6: {report:?}"
    );
    let storage = sequence_storage_for_puts(CAPPED_BODY, TWELVE, limits);
    let (report, domain, claim) = beside_a_pinned_overwrite(&storage);
    assert_eq!(
        (report.evicted, settled(&report)),
        (1, (15, 14)),
        "12 free units and the victim's 3 in flight against 1 + 2 * 3 + 7: {report:?}"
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
    let report = maintained(storage, &mut generous());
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
    wide_over(16)
}

fn wide_over(region: u64) -> Layout {
    let per_slot = slot_units(POOL as u64) as u32;
    Layout {
        units: FIRST_SLOT_UNIT + 3 * u64::from(per_slot) + region,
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
    let layout = wide_over(64);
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
        uncertified: 64,
        rest_ns: 50_000_000,
    };
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 64,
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

#[derive(Debug, PartialEq, Eq)]
struct ShutDoor {
    evicted: usize,
    refused: usize,
    left: u64,
    open_bytes: usize,
    invalidated: Result<bool, InvalidateError>,
    published: Result<(), FillPublishError>,
}

/// One upload holds its grant while the volume is `lacks` units below `low_units`.
fn invalidated_behind_the_shut_door(lacks: u64) -> ShutDoor {
    const REGION: u64 = 256;
    let layout = wide_over(REGION);
    let marks = VolumeWatermarks {
        low_units: 1 + lacks,
        min_free_slots: 1,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storage = recording(&layout, marks);
    let buffers = arena_with(4, 9);
    let mut dev = Device::laid_out(&storage, &buffers, layout);
    let free_units =
        || storage.pool_report().unwrap().ledger.unwrap().raw.free / crate::storage::IO_UNIT;
    let mut members = 0u32;
    while free_units() > 2 {
        members += 1;
        let fill = filled(&storage, &mut dev, &named(members), &[7; 40]);
        let published = fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut generous());
        drop(published.unwrap());
        let served = storage.service_fills(ShardIndex(0), TRIES, &mut generous());
        served.unwrap();
    }
    let upload = filled(&storage, &mut dev, &named(1 << 20), &[9; 40]);
    let (shard, session) = dev.pair();
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks: QUEUE,
        oldest_ns: 1 << 40,
        uncertified: 64,
        rest_ns: 50_000_000,
    };
    let own = Suffix {
        session,
        start: REGION - 10,
        certified: REGION - 10,
        end: REGION,
    };
    let opened =
        storage.with_suffix(|log| log.open((Crc32c::detect(), shard), (limits, &layout), own, 0));
    assert_eq!(opened, Ok(true), "premise: the tenure's suffix log opens");
    let shut = Some(Err(SuffixShort::Room));
    assert_eq!(storage.suffix_admits(2), shut, "premise: the door is shut");
    let (mut evicted, mut refused) = (0, 0);
    loop {
        let report = open(&storage, &mut generous());
        (evicted, refused) = (evicted + report.evicted, refused + report.suffix_refused);
        if report.evicted == 0 {
            break;
        }
        let written = storage.with_suffix(|log| {
            while let Some((lsn, _)) = super::recovery::suffix_tests::take(log) {
                log.written(lsn);
            }
        });
        written.expect("the capture mutex is free");
    }
    let invalidated = invalidate(&storage, &named(members)).map(|ended| ended.removed.is_some());
    let stands = storage.with_suffix(|log| (REGION - log.head(), log.queued().1));
    let (left, open_bytes) = stands.expect("the capture mutex is free");
    let published = upload.publish(&mut dev.volume, DEADLINE, TRIES, &mut generous());
    ShutDoor {
        evicted,
        refused,
        left,
        open_bytes,
        invalidated,
        published: published.map(drop),
    }
}

#[test]
fn an_invalidate_and_a_granted_upload_find_room_behind_every_eviction_of_a_shut_door() {
    let door = invalidated_behind_the_shut_door(589);
    assert_eq!(
        (&door.invalidated, &door.published),
        (&Ok(true), &Ok(())),
        "{door:?}"
    );
    assert_eq!(
        (door.left, door.refused > 0),
        (8, true),
        "five blocks for the upload, two for INVALIDATEs and one above the last record's: {door:?}"
    );
    assert!((160..=3 * 159).contains(&door.evicted), "{door:?}");
}

#[test]
fn an_upload_of_one_unit_evicts_one_member_and_writes_the_same_bytes_behind_a_shut_door() {
    let expected = ShutDoor {
        evicted: 1,
        refused: 0,
        left: 10,
        open_bytes: 10 + 25 + 25,
        invalidated: Ok(true),
        published: Ok(()),
    };
    assert_eq!(invalidated_behind_the_shut_door(1), expected);
}

fn sealed_beside_a_standing_waiter(waiting: u32) -> (u64, u64) {
    const ROUNDS: u32 = 200;
    const ROUND_NS: u64 = 100_000;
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
    for n in 0..ROUNDS {
        let fill = filled(&storage, &mut dev, &named(n), &[7; 40]);
        drop(
            fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut generous())
                .unwrap(),
        );
        storage
            .service_fills(ShardIndex(0), TRIES, &mut generous())
            .unwrap();
    }
    let (shard, session) = dev.pair();
    let limits = SuffixLimits {
        flush_ns: 2_000_000,
        queue_blocks: QUEUE,
        oldest_ns: 1 << 40,
        uncertified: 16,
        rest_ns: 10_000_000,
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
    let head = || storage.with_suffix(|log| log.head()).unwrap();
    let mut first = 0;
    for round in 0..ROUNDS {
        storage
            .platform
            .ticks(&[Some(1 + u64::from(round) * ROUND_NS)]);
        let gone = invalidate(&storage, &named(round)).unwrap();
        assert!(gone.removed.is_some(), "premise: the round has a removal");
        if round == 0 {
            let tail = storage.pool().suffix_tail.load(Ordering::Acquire);
            storage.maintain.window().ahead.made(tail);
        }
        if waiting > 0 {
            dev.volume.hasten_returns(waiting);
        }
        assert!(dev.tick_journal(16), "premise: the round writes its block");
        if round == 0 {
            first = head();
        }
    }
    (first, head())
}

#[test]
fn an_upload_that_waits_for_a_durable_removal_seals_one_block_early_and_leaves_the_rest_to_gather()
{
    use crate::bind::DeviceKind::{Ebs, Hdd, Nvme};
    use crate::storage::volume_fixture::OfKind;
    for (kind, waiting, early, sealed) in [
        (Ebs, 0, 0, Some(9)),
        (Ebs, 1, 1, Some(10)),
        (Nvme, 1, 0, Some(9)),
        (Hdd, 1, 0, None),
    ] {
        let _kind = match kind {
            Ebs => OfKind::hold(|facts| facts.kind = Ebs),
            Nvme => OfKind::hold(|facts| facts.kind = Nvme),
            Hdd => OfKind::hold(|facts| facts.kind = Hdd),
        };
        let (first, all) = sealed_beside_a_standing_waiter(waiting);
        assert_eq!(
            (first, sealed.map(|_| all)),
            (early, sealed),
            "{kind}, {waiting} waiting: the blocks sealed in the first of 200 rounds of 100 microseconds and in \
             all. A block seals 20 rounds behind its first record and the next opens a round later: rounds 20, 41 \
             and so on to 188, nine blocks. The early one goes in round 0, and nine follow in rounds 21, 42 and so \
             on to 189. A log that seals its open block for as long as the upload waits seals 200"
        );
    }
}

/// The selection's hold copies the victim's identity, so an eviction ends the mapping and names the victim in its
/// REMOVE record also where another thread holds the pool gate from the commit on. The form that reads the identity
/// under a hold of its own ends that commit `Contended` and records nothing.
#[test]
fn an_eviction_names_its_victim_in_the_log_while_the_pool_gate_is_busy_at_its_commit() {
    crate::storage::recovery::delta_tests::keep_removed();
    for busy in [false, true] {
        let layout = wide();
        let marks = VolumeWatermarks {
            low_units: 590,
            min_free_slots: 1,
            retired_units: u64::MAX,
            apart_units: u64::MAX,
            read_units: 0,
            spare_rights: 0,
        };
        let storage: Leaked = Box::leak(Box::new(recording(&layout, marks)));
        let buffers = arena_with(4, 9);
        let mut dev = Device::laid_out(storage, &buffers, layout);
        let slots = [1, 2, 3].map(|n| {
            let fill = filled(storage, &mut dev, &named(n), &[7; 40]);
            let lease = fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut generous());
            lease.unwrap().id()
        });
        let (shard, session) = dev.pair();
        let version = storage.pool().versions()[slots[0].slot_index()].load(Ordering::Relaxed);
        let limits = SuffixLimits {
            flush_ns: 0,
            queue_blocks: QUEUE,
            oldest_ns: 1 << 40,
            uncertified: 16,
            rest_ns: 50_000_000,
        };
        let own = Suffix {
            session,
            start: 0,
            certified: 0,
            end: 16,
        };
        let crc = Crc32c::detect();
        let opened = storage.with_suffix(|log| log.open((crc, shard), (limits, &layout), own, 0));
        assert_eq!(opened, Ok(true), "premise: the tenure's suffix log opens");
        let holder = busy.then(|| hold_pool_gate_during_commit(storage));
        let stepped = storage.evict_step(&mut generous(), |_, _| true).unwrap();
        if let Some(holder) = holder {
            super::evict_tests::release_holder(holder);
        }
        assert!(
            matches!(stepped.commit, Some(Commit::Evicted { victim, .. }) if victim == slots[0]),
            "busy {busy}: {stepped:?}"
        );
        let mut unit = Box::new([0; UNIT_LEN]);
        let lsn = storage.with_suffix(|log| {
            log.seal_cut();
            log.take(&mut unit)
        });
        let block = Block {
            shard,
            session,
            lsn: lsn.unwrap().expect("the eviction recorded its removal"),
        };
        let parts = decode(crc, block, session, &unit[..], Vec::new()).unwrap();
        let records: Vec<_> = (parts.iter())
            .map(|(head, body)| {
                Some(crate::storage::recovery::delta_tests::whole(
                    Record::decode(head.kind, body)?,
                    session,
                ))
            })
            .collect();
        let identity = Identity {
            key: named(1),
            allocation: slots[0].record_tag(),
            session,
            version,
        };
        let cause = Cause::Evict;
        assert_eq!(records, [Some(Record::Remove { identity, cause })]);
    }
}

const WIDE: u8 = 200;

struct Leased {
    storage: Leaked,
    members: Vec<u8>,
    leases: Vec<ExtentLease<'static, TestPlatform>>,
    reader: Registration<'static, TestPlatform>,
}

fn wide_at_the_hand(allowance: u64, leased: usize) -> Leased {
    wide_at_the_hand_below(4, allowance, leased)
}

fn wide_at_the_hand_below(low_units: u64, allowance: u64, leased: usize) -> Leased {
    let (storage, keys) = behind_wide(low_units, allowance);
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
            domain.in_flight_units,
            domain.retired_limit,
            domain.members
        ),
        (1, leased as u64, 0, allowance, 1 + members.len()),
        "premise: one unit is free, and the leases hold their members' units retired with none in flight: \
         {domain:?}"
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
    check_round(storage);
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
        expected.extend([(1, Ok(())); 2]);
        expected.extend([(0, Ok(())); 7]);
        assert_eq!(
            calls, expected,
            "allowance {allowance}: each of the first three calls takes the oldest one-unit member, whose unit \
             the next call returns, and the fourth reads four free units against the watermark of 4"
        );
        let domain = storage.domain_report().unwrap();
        assert_eq!(
            (
                domain.free_units,
                domain.retired_units,
                domain.in_flight,
                domain.members
            ),
            (4, leased as u64, 0, 1 + scene.members.len() - 3),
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
fn members_that_the_log_or_a_busy_shard_refuses_behind_passed_over_ones_go_in_their_order_later() {
    let marks = VolumeWatermarks {
        low_units: 4,
        min_free_slots: 1,
        retired_units: 3,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let two_units = crate::storage::IO_UNIT + 1;
    for (by_the_log, refusals) in [true, false]
        .into_iter()
        .flat_map(|by| [0, 1, 3, 5].map(|refusals| (by, refusals)))
    {
        let storage = &storage_arena(24, Some(marks), two_units, 1, 0, 40);
        for pair in 0..4 {
            publish(storage, key(WIDE + pair), u64::MAX, &vec![0; two_units]);
            publish(storage, key(100 + pair), u64::MAX, &[0; 1]);
        }
        let keys = fill_big(storage);
        let oldest = oldest_first(storage);
        let mut reader = storage.register().unwrap();
        let newest = *keys.last().unwrap();
        let lease = lookup(&mut reader, &key(newest), RETRIES).unwrap();
        invalidate(storage, &key(newest)).unwrap();
        let shard = super::attempt_tests::gate(storage);
        for refusal in 0..refusals {
            let guard = (!by_the_log).then(|| shard.try_lock().unwrap());
            storage.with_suffix(|log| log.hold(by_the_log)).unwrap();
            let step = storage.evict_step(&mut generous(), |_, _| true).unwrap();
            storage.with_suffix(|log| log.hold(false)).unwrap();
            drop(guard);
            let refused = match by_the_log {
                true => Commit::History,
                false => Commit::Contended,
            };
            assert_eq!(
                (step.commit, step.hand_gate),
                (Some(refused), None),
                "premise: refusal {refusal} meets a free pool gate: {step:?}"
            );
        }
        let victims: Vec<Option<usize>> = (0..4)
            .map(|_| {
                let step = storage.evict_step(&mut generous(), |_, _| true).unwrap();
                drain(storage);
                match step.commit {
                    Some(Commit::Evicted { victim, .. }) => Some(victim.slot_index()),
                    _ => None,
                }
            })
            .collect();
        assert_eq!(
            victims,
            [1, 3, 5, 7].map(|at| Some(oldest[at])),
            "{refusals} refusals, by the log: {by_the_log}. The queue begins with four two-unit members, each \
             with a one-unit member behind it, and one retired unit of an allowance of 3 leaves room for one \
             unit. Such a refusal can pass at the next step, so the one-unit members go in their order. The \
             form that puts the hand past a refused member takes one that many places newer first"
        );
        drop(lease);
    }
}

#[test]
fn a_refused_candidate_that_a_busy_pool_gate_keeps_the_hand_from_is_the_next_step_s_victim() {
    let storage: Leaked = Box::leak(Box::new(ready(LOW)));
    fill_big(storage);
    let oldest = oldest_first(storage);
    storage.with_suffix(|log| log.hold(true)).unwrap();
    REFUSING.set(Some(storage));
    OBSERVE_COMMIT.set(Some(|_, commit| {
        if commit.is_some() {
            hold_pool_gate(REFUSING.take().unwrap());
        }
    }));
    let step = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    OBSERVE_COMMIT.set(None);
    release_holder();
    storage.with_suffix(|log| log.hold(false)).unwrap();
    assert_eq!(
        (step.commit, step.hand_gate, hand(storage)),
        (
            Some(Commit::History),
            Some(GateError::Contended),
            oldest[1] as u32
        ),
        "premise: the log refuses the oldest member, and the busy pool gate leaves the hand past it"
    );
    let next = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    assert!(
        matches!(next.commit, Some(Commit::Evicted { victim, .. }) if victim.slot_index() == oldest[0]),
        "a step whose hand finds the pool gate busy names the refused member for the next step, which takes it. \
         The form that names none takes the second oldest: {next:?}"
    );
}

#[test]
fn a_poisoned_capture_mutex_behind_the_second_victim_counts_with_contended_and_the_stage_goes_on() {
    let (storage, report) = ended_by(|storage| {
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
    assert_eq!(
        storage.capture_lost(),
        0,
        "a poisoned capture mutex is no lost try of the pool's count"
    );
}

#[test]
fn a_cold_member_behind_a_read_one_is_the_victim_and_each_member_the_pass_leaves_keeps_its_mark() {
    let marks = VolumeWatermarks {
        low_units: 4,
        min_free_slots: 1,
        retired_units: 3,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let two_units = crate::storage::IO_UNIT + 1;
    let storage = &storage_arena(16, Some(marks), two_units, 1, 0, 40);
    publish(storage, key(WIDE), u64::MAX, &vec![0; two_units]);
    publish(storage, key(WIDE + 1), u64::MAX, &vec![0; two_units]);
    let keys = fill_big(storage);
    let oldest = oldest_first(storage);
    let mut reader = storage.register().unwrap();
    for n in [WIDE + 1, keys[0]] {
        drop(lookup(&mut reader, &key(n), RETRIES).unwrap());
    }
    let newest = *keys.last().unwrap();
    let lease = lookup(&mut reader, &key(newest), RETRIES).unwrap();
    invalidate(storage, &key(newest)).unwrap();
    let marked = || -> Vec<bool> {
        let records = storage.live_pool().unwrap().records();
        (oldest[..3].iter())
            .map(|&slot| records[slot].ident.load(Ordering::Relaxed) & VISITED != 0)
            .collect()
    };
    assert_eq!(
        marked(),
        [false, true, true],
        "premise: the queue's three oldest members are an unread two-unit member, a read two-unit member \
         and a read one-unit member"
    );
    for (call, cold) in [keys[1], keys[2]].into_iter().enumerate() {
        let (report, removed) = removals(storage, &mut generous());
        assert_eq!(
            removed,
            vec![fingerprint(storage, cold)],
            "call {call}: one unit of room beside the leased unit, so the victim is the oldest unread \
             one-unit member, behind the read one: {report:?}"
        );
        assert_eq!(
            marked(),
            [false, true, true],
            "call {call}: the refused member stays unmarked, and the read members the pass leaves, one too \
             wide and one that fits, stay marked"
        );
    }
    drop(lease);
}

/// The volume holds `resident` two-unit members. A lease keeps one invalidated object's two units retired. The
/// retired allowance is 4 units, so one unit of room remains.
struct TwoUnit {
    storage: Leaked,
    names: Vec<[u8; 32]>,
    reader: Registration<'static, TestPlatform>,
    leased: ExtentLease<'static, TestPlatform>,
}

fn two_unit_members(resident: u32) -> TwoUnit {
    let marks = VolumeWatermarks {
        low_units: 6,
        min_free_slots: 1,
        retired_units: 4,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let two_units = crate::storage::IO_UNIT + 1;
    let objects = resident as usize + 1;
    let mut storage = storage_arena(2 * objects + 2, Some(marks), two_units, 1, 0, objects + 33);
    storage.install_hasher(KeyHasher::with_key_pair(0x5eed_0695, 0x5eed_4096));
    let storage: Leaked = Box::leak(Box::new(storage));
    let names: Vec<_> = (0..=resident).map(named).collect();
    for name in &names {
        publish(storage, *name, u64::MAX, &vec![0; two_units]);
    }
    let mut reader = storage.register().unwrap();
    let leased = lookup(&mut reader, &names[resident as usize], RETRIES).unwrap();
    invalidate(storage, &names[resident as usize]).unwrap();
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (
            domain.members,
            domain.retired_units,
            domain.in_flight_units,
            domain.free_units
        ),
        (resident as usize, 2, 0, 2),
        "premise: the lease holds two units retired with none in flight, and two units are free: {domain:?}"
    );
    TwoUnit {
        storage,
        names,
        reader,
        leased,
    }
}

#[test]
fn a_queue_of_members_wider_than_the_room_costs_one_pass_and_then_one_visit_a_call() {
    let scene = two_unit_members(6);
    let storage = scene.storage;
    let wide = oldest_first(storage)[0];
    for (call, visits) in [6, 1, 1].into_iter().enumerate() {
        let report = open(storage, &mut generous());
        assert_eq!(
            (
                report.evicted,
                report.headroom.visited,
                report.beyond_allowance,
                report.blocked_by_readers_or_io,
                report.headroom.done,
                report.contended
            ),
            (0, visits, true, false, true, 0),
            "call {call}: two retired units of 4 leave one unit of room. The first call prices each of the \
             six two-unit members once, and a later call prices the hand's member alone while the room \
             and the members stand: {report:?}"
        );
        assert_eq!(hand(storage), wide as u32, "call {call}");
        assert_eq!(report.more_work, call == 0, "call {call}: {report:?}");
    }
    drop(scene.leased);
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        removed,
        vec![storage.route(&scene.names[0]).unwrap().fingerprint()],
        "the lease's end returns the two retired units, so the room is the whole allowance and the oldest \
         member is the victim: {report:?}"
    );
}

#[test]
fn a_pass_the_budget_ends_partway_rests_the_hand_on_its_next_member_and_keeps_the_commit_reserve() {
    let scene = two_unit_members(6);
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
fn members_that_fit_and_are_read_again_before_each_call_give_each_of_ten_calls_its_victim() {
    let mut scene = wide_at_the_hand_below(12, 3, 1);
    let storage = scene.storage;
    let mut taken = Vec::new();
    let mut ends = Vec::new();
    for _ in 0..10 {
        for &n in &scene.members {
            drop(lookup(&mut scene.reader, &key(n), RETRIES));
        }
        let (report, removed) = removals(storage, &mut generous());
        ends.push((removed.len(), report.beyond_allowance, report.headroom.done));
        taken.extend(removed);
    }
    assert_eq!(
        ends,
        [(1, true, true); 10],
        "before each call every one-unit member is marked and fits the one unit of room, so each call takes \
         one, and its unit fills the allowance"
    );
    let oldest: Vec<u64> = (scene.members[..10].iter())
        .map(|&n| fingerprint(storage, n))
        .collect();
    assert_eq!(
        taken, oldest,
        "each call takes the oldest marked member that fits"
    );
    assert_eq!(
        lookup(&mut scene.reader, &key(WIDE), RETRIES).map(drop),
        Ok(()),
        "the wide member stays resident"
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
        let report = maintained(storage, &mut generous());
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

#[test]
fn a_round_continues_only_from_the_member_its_pass_stopped_at() {
    let marks = VolumeWatermarks {
        low_units: 4,
        min_free_slots: 1,
        retired_units: 3,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let two_units = crate::storage::IO_UNIT + 1;
    let storage = &storage_arena(16, Some(marks), two_units, 1, 0, 40);
    let (small, leased) = (1, 2);
    for n in [WIDE, WIDE + 1] {
        publish(storage, key(n), u64::MAX, &vec![0; two_units]);
    }
    publish(storage, key(small), u64::MAX, &[small; 100]);
    for n in [WIDE + 2, WIDE + 3] {
        publish(storage, key(n), u64::MAX, &vec![0; two_units]);
    }
    publish(storage, key(leased), u64::MAX, &[leased; 100]);
    let mut reader = storage.register().unwrap();
    drop(lookup(&mut reader, &key(small), RETRIES).unwrap());
    let lease = lookup(&mut reader, &key(leased), RETRIES).unwrap();
    invalidate(storage, &key(leased)).unwrap();
    let oldest = oldest_first(storage);
    let bundle = storage.commit_bundle();
    let step = storage
        .evict_step(&mut WorkBudget::new(SELECT_MIN + bundle + 6), |_, _| true)
        .unwrap();
    assert_eq!(
        (
            step.visited,
            step.commit,
            step.budget_exhausted,
            hand(storage)
        ),
        (2, None, true, oldest[2] as u32),
        "one unit of room beside the leased unit: the step prices the two oldest two-unit members and its \
         visits end at the read one-unit member"
    );
    let step = storage
        .evict_step(&mut WorkBudget::new(SELECT_MIN + bundle), |_, _| true)
        .unwrap();
    assert_eq!(
        (step.visited, step.cleared, step.commit, hand(storage)),
        (1, 1, None, oldest[3] as u32),
        "a step that funds no priced visit selects at the hand: it clears the one-unit member's mark and \
         leaves the hand behind it"
    );
    let step = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    assert!(
        matches!(step.commit, Some(Commit::Evicted { fingerprint: taken, .. }) if taken == fingerprint(storage, small)),
        "the hand has left the member the first step's pass stopped at, so the next pass prices every \
         other member and takes the one-unit member: {step:?}"
    );
    drop(lease);
}

#[test]
fn a_pass_whose_visits_end_on_marked_members_that_fit_takes_the_first_of_them() {
    let mut scene = wide_at_the_hand(3, 1);
    let storage = scene.storage;
    for &n in &scene.members {
        drop(lookup(&mut scene.reader, &key(n), RETRIES).unwrap());
    }
    let bundle = storage.commit_bundle();
    let mut budget = WorkBudget::new(SELECT_MIN + bundle + 12);
    let step = storage.evict_step(&mut budget, |_, _| true).unwrap();
    assert!(
        matches!(step.commit, Some(Commit::Evicted { fingerprint: taken, .. }) if taken == fingerprint(storage, scene.members[0])),
        "the step takes the oldest marked one-unit member: {step:?}"
    );
    assert_eq!(
        (step.visited, step.priced, step.budget_exhausted, step.units),
        (3, 1, false, 1),
        "12 steps above the first visit fund two priced visits behind the wide member. Both members are \
         marked and fit: the first is priced and remembered, and the second costs its visit alone"
    );
}

#[test]
fn members_that_fit_and_are_held_behind_a_refused_member_name_the_readers_beside_the_allowance() {
    let mut scene = wide_at_the_hand(3, 1);
    let storage = scene.storage;
    let held: Vec<_> = (scene.members.iter())
        .map(|&n| lookup(&mut scene.reader, &key(n), RETRIES).unwrap())
        .collect();
    let report = open(storage, &mut generous());
    assert_eq!(
        (
            report.evicted,
            report.beyond_allowance,
            report.blocked_by_readers_or_io,
            report.headroom.done
        ),
        (0, true, true, true),
        "every one-unit member fits the one unit of room and a lease holds each: {report:?}"
    );
    drop(held);
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        removed,
        vec![fingerprint(storage, scene.members[0])],
        "with the leases ended the next call takes the oldest one-unit member: {report:?}"
    );
    let mut scene = two_unit_members(6);
    let held = lookup(&mut scene.reader, &scene.names[1], RETRIES).unwrap();
    let report = open(scene.storage, &mut generous());
    assert_eq!(
        (
            report.evicted,
            report.beyond_allowance,
            report.blocked_by_readers_or_io,
            report.headroom.done
        ),
        (0, true, false, true),
        "control: the leased member holds two units against one unit of room, so its lease blocks no \
         victim: {report:?}"
    );
    drop(held);
}

#[test]
fn a_queue_longer_than_a_call_funds_names_the_allowance_after_one_round_and_then_costs_a_visit_a_call()
 {
    const WORK: usize = 1 << 12;
    const MEMBERS: u32 = 1500;
    let scene = two_unit_members(MEMBERS);
    let storage = scene.storage;
    let mut round = Vec::new();
    loop {
        let report = open(storage, &mut WorkBudget::new(WORK));
        round.push(report.headroom.visited);
        assert_eq!(report.evicted, 0, "{report:?}");
        if report.beyond_allowance {
            assert!(
                report.headroom.done && !report.more_work,
                "the call that ends the round leaves no work: {report:?}"
            );
            break;
        }
        assert!(
            !report.headroom.done && report.more_work,
            "a call inside the round ends on its budget with work left: {report:?}"
        );
        assert!(
            round.len() < 16,
            "no call names the allowance; visits of each call: {round:?}"
        );
    }
    assert!(
        round.len() > 1,
        "premise: one call funds fewer visits than the queue has members: {round:?}"
    );
    assert_eq!(
        round.iter().sum::<usize>(),
        MEMBERS as usize,
        "the calls of one round price each member once: {round:?}"
    );
    for call in 0..10 {
        let report = open(storage, &mut WorkBudget::new(WORK));
        assert_eq!(
            (
                report.evicted,
                report.headroom.visited,
                report.beyond_allowance,
                report.headroom.done,
                report.more_work
            ),
            (0, 1, true, true, false),
            "call {call} behind the round prices the hand's member alone: {report:?}"
        );
    }
    let small = named(MEMBERS + 1);
    publish(storage, small, u64::MAX, &[7; 100]);
    let (report, taken) = removals(storage, &mut WorkBudget::new(WORK));
    assert_eq!(
        (taken, report.headroom.visited),
        (vec![], 2),
        "a one-unit member published behind the round is the one member the round has yet to price. \
         The call visits the hand's member and the new member, which fits the room and stays as the \
         newest member. The round refused each older member at this room, and a member holds its \
         units while it is linked, so the call visits none of them: {report:?}"
    );
}

const LEASED: u32 = 1 << 30;
const PUBLISHED: u32 = 1 << 20;

/// The volume holds one member of each of `sizes` units, oldest first, under a retired allowance of `allowance`
/// units. A lease keeps each invalidated object of `leased` units retired. `spare + 2` units are free under a
/// watermark of `spare + 6`.
struct Sized {
    storage: Leaked,
    names: Vec<[u8; 32]>,
    reader: Registration<'static, TestPlatform>,
    leases: Vec<ExtentLease<'static, TestPlatform>>,
}

fn body(units: usize) -> Vec<u8> {
    vec![0; (units - 1) * crate::storage::IO_UNIT + 1]
}

fn sized_members(sizes: &[usize], leased: &[usize], allowance: u64, spare: usize) -> Sized {
    sized_members_under(1, sizes, leased, allowance, spare)
}

fn sized_members_under(
    min_free_slots: usize,
    sizes: &[usize],
    leased: &[usize],
    allowance: u64,
    spare: usize,
) -> Sized {
    let marks = VolumeWatermarks {
        low_units: spare as u64 + 6,
        min_free_slots,
        retired_units: allowance,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let widest = sizes.iter().chain(leased).copied().max().unwrap();
    let held: usize = sizes.iter().chain(leased).sum();
    let slots = sizes.len() + leased.len() + spare + 33;
    let cap = body(widest).len();
    let mut storage = storage_arena(held + spare + 2, Some(marks), cap, 1, 0, slots);
    storage.install_hasher(KeyHasher::with_key_pair(0x5eed_0695, 0x5eed_4096));
    let storage: Leaked = Box::leak(Box::new(storage));
    let names: Vec<_> = (0..sizes.len() as u32).map(named).collect();
    for (name, &units) in names.iter().zip(sizes) {
        publish(storage, *name, u64::MAX, &body(units));
    }
    let mut reader = storage.register().unwrap();
    let leases = (leased.iter().enumerate())
        .map(|(n, &units)| {
            let name = named(LEASED + n as u32);
            publish(storage, name, u64::MAX, &body(units));
            let lease = lookup(&mut reader, &name, RETRIES).unwrap();
            invalidate(storage, &name).unwrap();
            lease
        })
        .collect();
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (
            domain.members,
            domain.retired_units,
            domain.in_flight_units,
            domain.free_units
        ),
        (
            sizes.len(),
            leased.iter().sum::<usize>() as u64,
            0,
            spare as u64 + 2
        ),
        "premise: the leases hold their objects' units retired with none in flight: {domain:?}"
    );
    Sized {
        storage,
        names,
        reader,
        leases,
    }
}

#[test]
fn a_member_published_behind_a_round_costs_one_visit_and_the_one_that_fits_is_taken_behind_the_next_publish()
 {
    const PUBLISHES: u32 = 100;
    const SMALL: u32 = PUBLISHES / 2;
    let scene = sized_members(&[2; 6], &[2], 4, 2 * PUBLISHES as usize);
    let storage = scene.storage;
    let wide = oldest_first(storage)[0];
    let round = open(storage, &mut generous());
    assert_eq!(
        (round.headroom.visited, round.beyond_allowance),
        (6, true),
        "premise: two retired units of 4 leave one unit of room, and one round prices the six two-unit \
         members: {round:?}"
    );
    let mut visits = Vec::new();
    for n in 0..PUBLISHES {
        let units = if n == SMALL { 1 } else { 2 };
        publish(storage, named(PUBLISHED + n), u64::MAX, &body(units));
        if n == SMALL + 1 {
            let small = storage.route(&named(PUBLISHED + SMALL)).unwrap();
            let (report, removed) = removals(storage, &mut generous());
            assert_eq!(
                (removed, report.headroom.visited),
                (vec![small.fingerprint()], 3),
                "publish {n}: the one-unit member fits the room and a newer member is linked. The call's \
                 first step visits the hand's member and the one-unit member, which it takes, and the \
                 step behind that victim prices the hand's member with no room left: {report:?}"
            );
            let report = open(storage, &mut generous());
            let domain = storage.domain_report().unwrap();
            assert_eq!(
                (report.headroom.visited, domain.retired_units),
                (2, 2),
                "publish {n}: the next call returns the victim's unit and prices the hand's member and \
                 the two-unit member published last: {report:?}"
            );
            continue;
        }
        for call in 0..2 {
            let report = open(storage, &mut generous());
            assert_eq!(
                (
                    report.evicted,
                    report.beyond_allowance,
                    report.headroom.done
                ),
                (0, true, true),
                "publish {n}, call {call}: {report:?}"
            );
            visits.push(report.headroom.visited);
        }
        assert_eq!(hand(storage), wide as u32, "publish {n}");
    }
    let expected: Vec<usize> = (0..PUBLISHES)
        .filter(|&n| n != SMALL + 1)
        .flat_map(|n| if n == SMALL { [2, 2] } else { [2, 1] })
        .collect();
    assert_eq!(
        visits, expected,
        "the call behind a publish of a two-unit member visits the hand's member and the new member, and \
         the call behind that one the hand's member alone. The one-unit member fits the room and is the \
         newest member, so each call behind its publish visits the hand's member and that member and \
         takes neither. A pass over the older members, which the round refused at this room, would \
         cost 6 visits and more"
    );
}

#[test]
fn the_newest_member_that_alone_fits_the_room_stays_and_each_call_names_the_allowance_until_a_return()
 {
    for read in [false, true] {
        let mut scene = sized_members(&[2, 2, 2, 1], &[2], 4, 2);
        let storage = scene.storage;
        let newest = *scene.names.last().unwrap();
        if read {
            drop(lookup(&mut scene.reader, &newest, RETRIES).unwrap());
        }
        let round = open(storage, &mut generous());
        assert_eq!(
            (
                round.evicted,
                round.headroom.visited,
                round.beyond_allowance,
                round.headroom.done
            ),
            (0, 4, true, true),
            "read {read}: two retired units of 4 leave one unit of room. One round refuses the three \
             two-unit members, and the one-unit member fits and is the newest member, so the round \
             takes none: {round:?}"
        );
        for call in 0..8 {
            let report = open(storage, &mut generous());
            assert_eq!(
                (
                    report.evicted,
                    report.headroom.visited,
                    report.beyond_allowance,
                    report.headroom.done
                ),
                (0, 2, true, true),
                "read {read}, call {call}: each call behind the round visits the hand's member and the \
                 newest member and ends its stage: {report:?}"
            );
        }
        drop(scene.leases.pop());
        let (report, removed) = removals(storage, &mut generous());
        assert_eq!(
            removed,
            vec![storage.route(&scene.names[0]).unwrap().fingerprint()],
            "read {read}: the lease's end lets the call's Reclaim stage return the two retired units, \
             so the hand's member, the oldest, fits the room and goes: {report:?}"
        );
        assert!(
            lookup(&mut scene.reader, &newest, RETRIES).is_ok(),
            "read {read}: the newest member stays"
        );
    }
}

#[test]
fn the_two_newest_members_that_alone_fit_the_room_stay_under_a_watermark_of_three_slots() {
    let mut scene = sized_members_under(3, &[2, 2, 1, 1], &[2], 4, 2);
    let storage = scene.storage;
    let round = open(storage, &mut generous());
    assert_eq!(
        (
            round.evicted,
            round.headroom.visited,
            round.beyond_allowance,
            round.headroom.done
        ),
        (0, 4, true, true),
        "one unit of room refuses the two two-unit members, and the two one-unit members fit and are \
         among the three objects bound last with no met reading, so the round takes none: {round:?}"
    );
    for call in 0..4 {
        let report = open(storage, &mut generous());
        assert_eq!(
            (
                report.evicted,
                report.headroom.visited,
                report.beyond_allowance,
                report.headroom.done
            ),
            (0, 2, true, true),
            "call {call}: each call behind the round visits the hand's member and the older of the two \
             kept members, which fits, and ends its stage: {report:?}"
        );
    }
    drop(scene.leases.pop());
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        removed,
        vec![storage.route(&scene.names[0]).unwrap().fingerprint()],
        "the lease's end returns the two retired units, so the hand's member fits the room and \
         goes: {report:?}"
    );
    for name in &scene.names[2..] {
        assert!(lookup(&mut scene.reader, name, RETRIES).is_ok());
    }
}

#[test]
fn a_lease_that_ends_behind_a_round_starts_a_pass_over_the_members_the_round_refused() {
    let mut scene = sized_members(&[3, 2, 2, 2], &[2, 1], 5, 2);
    let storage = scene.storage;
    let round = open(storage, &mut generous());
    assert_eq!(
        (
            round.evicted,
            round.headroom.visited,
            round.beyond_allowance
        ),
        (0, 4, true),
        "premise: three retired units of 5 leave one unit of room, and one round refuses the four \
         members: {round:?}"
    );
    publish(storage, named(PUBLISHED), u64::MAX, &body(2));
    let report = open(storage, &mut generous());
    assert_eq!(
        (
            report.evicted,
            report.headroom.visited,
            report.beyond_allowance
        ),
        (0, 2, true),
        "premise: the call behind the publish visits the hand's member and the new member: {report:?}"
    );
    drop(scene.leases.pop());
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        removed,
        vec![storage.route(&scene.names[1]).unwrap().fingerprint()],
        "the end of the one-unit lease leaves two retired units and two units of room. The three-unit \
         member at the hand stays refused, and a pass over the members the round refused at one unit \
         takes the oldest two-unit member: {report:?}"
    );
}

#[test]
fn a_member_refused_under_a_smaller_room_is_taken_once_the_room_it_fits_returns() {
    let mut scene = sized_members(&[3, 3, 3], &[2], 5, 8);
    let storage = scene.storage;
    let round = open(storage, &mut generous());
    assert_eq!(
        (
            round.evicted,
            round.headroom.visited,
            round.beyond_allowance
        ),
        (0, 3, true),
        "premise: two retired units of 5 leave two units of room, and one round refuses the three \
         three-unit members: {round:?}"
    );
    let (small, two) = (named(PUBLISHED), named(PUBLISHED + 1));
    publish(storage, small, u64::MAX, &body(1));
    let lease = lookup(&mut scene.reader, &small, RETRIES).unwrap();
    invalidate(storage, &small).unwrap();
    publish(storage, two, u64::MAX, &body(2));
    publish(storage, named(PUBLISHED + 2), u64::MAX, &body(3));
    let report = open(storage, &mut generous());
    assert_eq!(
        (
            report.evicted,
            report.headroom.visited,
            report.beyond_allowance
        ),
        (0, 3, true),
        "the lease on the invalidated one-unit object leaves one unit of room, which refuses the new \
         two-unit member and the three-unit member published behind it: {report:?}"
    );
    drop(lease);
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        removed,
        vec![storage.route(&two).unwrap().fingerprint()],
        "the lease's end returns two units of room, the room that refused the three-unit members. \
         The two-unit member was refused at one unit, so the larger room starts a pass, which takes \
         it: {report:?}"
    );
}

#[test]
fn a_round_a_publish_interrupts_goes_on_and_prices_each_member_once() {
    const WORK: usize = 1 << 12;
    const MEMBERS: usize = 1500;
    let scene = sized_members(&[2; MEMBERS], &[2], 4, 2);
    let storage = scene.storage;
    let first = open(storage, &mut WorkBudget::new(WORK));
    assert!(
        !first.beyond_allowance && first.more_work && first.headroom.visited < MEMBERS / 2,
        "premise: the first call ends inside the round: {first:?}"
    );
    publish(storage, named(PUBLISHED), u64::MAX, &body(2));
    let mut round = vec![first.headroom.visited];
    loop {
        let report = open(storage, &mut WorkBudget::new(WORK));
        round.push(report.headroom.visited);
        assert_eq!(report.evicted, 0, "{report:?}");
        if report.beyond_allowance {
            break;
        }
        if round.len() == 2 {
            invalidate(storage, &scene.names[5]).unwrap();
        }
        assert!(
            round.len() < 16,
            "no call names the allowance; visits of each call: {round:?}"
        );
    }
    assert_eq!(
        round.iter().sum::<usize>(),
        MEMBERS + 1,
        "the round goes on from the member its first call stopped at, prices each member it began \
         with once, and then prices the member published inside it. A member that leaves the queue \
         behind its visit, between two calls of the round, changes none of it: {round:?}"
    );
    for call in 0..3 {
        let report = open(storage, &mut WorkBudget::new(WORK));
        assert_eq!(
            (
                report.evicted,
                report.headroom.visited,
                report.beyond_allowance
            ),
            (0, 1, true),
            "call {call} behind the round prices the hand's member alone: {report:?}"
        );
    }
}

#[test]
fn a_refused_commit_of_a_member_published_behind_a_round_leaves_the_next_that_fits_to_the_next_call()
 {
    let scene = sized_members(&[2; 6], &[2], 4, 8);
    let storage = scene.storage;
    let round = open(storage, &mut generous());
    assert_eq!(
        (round.headroom.visited, round.beyond_allowance),
        (6, true),
        "premise: one round refuses the six two-unit members at one unit of room: {round:?}"
    );
    let [replacing, wide, small] = [0, 1, 2].map(|n| named(PUBLISHED + n));
    publish(storage, replacing, u64::MAX, &body(1));
    publish(storage, wide, u64::MAX, &body(2));
    publish(storage, small, u64::MAX, &body(1));
    publish(storage, named(PUBLISHED + 3), u64::MAX, &body(2));
    let attempt = super::attempt_tests::begin(storage, &replacing).unwrap();
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        (removed, report.replacing),
        (vec![], 1),
        "the oldest member published behind the round fits, and the attempt on its key refuses its \
         commit: {report:?}"
    );
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        removed,
        vec![storage.route(&small).unwrap().fingerprint()],
        "the refused commit ends the round and leaves the hand past its member, so the next call's \
         pass starts behind the two-unit member there and takes the next one-unit member: {report:?}"
    );
    drop(attempt);
}

#[test]
fn a_publish_behind_the_exit_of_the_round_s_newest_member_costs_one_visit() {
    let scene = sized_members(&[2; 6], &[2], 4, 8);
    let storage = scene.storage;
    let round = open(storage, &mut generous());
    assert_eq!(
        (round.headroom.visited, round.beyond_allowance),
        (6, true),
        "premise: one round refuses the six two-unit members at one unit of room: {round:?}"
    );
    invalidate(storage, &scene.names[5]).unwrap();
    let report = open(storage, &mut generous());
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (
            report.headroom.visited,
            report.beyond_allowance,
            domain.retired_units,
            domain.members
        ),
        (1, true, 2, 5),
        "the newest member leaves the queue and the call returns its units, so the room stands and \
         the call prices the hand's member alone: {report:?}"
    );
    publish(storage, named(PUBLISHED), u64::MAX, &body(2));
    let report = open(storage, &mut generous());
    assert_eq!(
        (
            report.evicted,
            report.headroom.visited,
            report.beyond_allowance
        ),
        (0, 2, true),
        "the round's newest member is now the newest of the five it still holds, so the call visits \
         the hand's member and the one member published since. A pass over the five costs 6 \
         visits: {report:?}"
    );
    let small = named(PUBLISHED + 1);
    publish(storage, small, u64::MAX, &body(1));
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        (removed, report.headroom.visited),
        (vec![], 2),
        "a one-unit member published next is priced and stays: it fits the room and is the newest \
         member: {report:?}"
    );
    publish(storage, named(PUBLISHED + 2), u64::MAX, &body(2));
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        (removed, report.headroom.visited),
        (vec![storage.route(&small).unwrap().fingerprint()], 3),
        "behind one more publish the one-unit member is priced and taken: {report:?}"
    );
}

#[test]
fn a_round_in_progress_turns_at_its_newest_member_and_reaches_each_member_it_began_with() {
    let mut scene = sized_members(&[1, 2, 2, 2, 2, 2, 2, 2], &[2], 4, 4);
    let storage = scene.storage;
    drop(lookup(&mut scene.reader, &scene.names[0], RETRIES).unwrap());
    let oldest = oldest_first(storage);
    let bundle = storage.commit_bundle();
    let mut budget = WorkBudget::new(SELECT_MIN + bundle + SELECT_PER_VISIT + 12);
    let step = storage.evict_step(&mut budget, |_, _| true).unwrap();
    assert_eq!(
        (
            step.visited,
            step.cleared,
            step.priced,
            step.commit,
            step.budget_exhausted,
            hand(storage)
        ),
        (4, 1, 2, None, true, oldest[4] as u32),
        "premise: the step clears the read one-unit member's mark at the tail, refuses the two-unit \
         member behind it and two more, and its visits end with five members of the round left"
    );
    publish(storage, named(PUBLISHED), u64::MAX, &body(2));
    let step = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    assert!(
        matches!(step.commit, Some(Commit::Evicted { victim, .. }) if victim.slot_index() == oldest[0]),
        "the round goes on behind the publish: its pass turns at the newest member it began with and \
         reaches the one-unit member at the tail, which fits the one unit of room: {step:?}"
    );
    assert_eq!(
        (step.visited, step.priced),
        (5, 5),
        "the step visits the four two-unit members the round had left and the one-unit member. A pass \
         started again behind the publish costs a sixth visit"
    );
}

#[test]
fn a_member_published_behind_a_round_that_fits_under_a_lease_is_taken_once_the_lease_ends() {
    let mut scene = sized_members(&[2; 6], &[2], 4, 8);
    let storage = scene.storage;
    let round = open(storage, &mut generous());
    assert_eq!(
        (round.headroom.visited, round.beyond_allowance),
        (6, true),
        "premise: one round refuses the six two-unit members at one unit of room: {round:?}"
    );
    let (small, wide) = (named(PUBLISHED), named(PUBLISHED + 1));
    publish(storage, small, u64::MAX, &body(1));
    let lease = lookup(&mut scene.reader, &small, RETRIES).unwrap();
    publish(storage, wide, u64::MAX, &body(2));
    for call in 0..2 {
        let report = open(storage, &mut generous());
        assert_eq!(
            (
                report.evicted,
                report.headroom.visited,
                report.beyond_allowance,
                report.blocked_by_readers_or_io
            ),
            (0, 3, true, true),
            "call {call}: the one-unit member fits and a lease holds it, so the call visits the hand's \
             member, the leased member and the two-unit member behind it, and names the readers: \
             {report:?}"
        );
    }
    drop(lease);
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        removed,
        vec![storage.route(&small).unwrap().fingerprint()],
        "with the lease ended the call takes the one-unit member: {report:?}"
    );
}

#[test]
fn a_step_whose_visits_end_behind_a_leased_member_that_fits_leaves_the_next_step_the_member_behind_it()
 {
    let mut scene = sized_members(&[2; 6], &[2], 4, 8);
    let storage = scene.storage;
    let round = open(storage, &mut generous());
    assert_eq!(
        (round.headroom.visited, round.beyond_allowance),
        (6, true),
        "premise: one round refuses the six two-unit members at one unit of room: {round:?}"
    );
    let (leased, free) = (named(PUBLISHED), named(PUBLISHED + 1));
    publish(storage, leased, u64::MAX, &body(1));
    let lease = lookup(&mut scene.reader, &leased, RETRIES).unwrap();
    let fits = publish(storage, free, u64::MAX, &body(1));
    publish(storage, named(PUBLISHED + 2), u64::MAX, &body(2));
    let funded = SELECT_MIN + storage.commit_bundle() + PRICED_VISIT;
    let mut budget = WorkBudget::new(funded);
    let step = storage.evict_step(&mut budget, |_, _| true).unwrap();
    check_round(storage);
    assert_eq!(
        (
            step.visited,
            step.held,
            step.commit,
            step.budget_exhausted,
            hand(storage)
        ),
        (2, 1, None, true, fits.slot_index() as u32),
        "the step funds the hand's member and one priced visit, which the leased one-unit member takes. \
         The round did not move, so the step ends it and rests the hand on the member it would visit \
         next: {step:?}"
    );
    let mut budget = WorkBudget::new(funded);
    let step = storage.evict_step(&mut budget, |_, _| true).unwrap();
    assert!(
        matches!(step.commit, Some(Commit::Evicted { victim, .. }) if victim == fits),
        "the next step starts at the unleased one-unit member and takes it. A step that started at the \
         leased member again would end there in every call: {step:?}"
    );
    assert_eq!(step.visited, 1, "{step:?}");
    drop(lease);
}

#[test]
fn a_step_that_funds_no_priced_visit_behind_a_round_leaves_the_next_step_the_member_published_since()
 {
    for above in 0..PRICED_VISIT {
        let scene = sized_members(&[2; 6], &[2], 4, 8);
        let storage = scene.storage;
        let round = open(storage, &mut generous());
        assert_eq!(
            (round.headroom.visited, round.beyond_allowance),
            (6, true),
            "premise: one round refuses the six two-unit members at one unit of room: {round:?}"
        );
        let fits = publish(storage, named(PUBLISHED), u64::MAX, &body(1));
        publish(storage, named(PUBLISHED + 1), u64::MAX, &body(2));
        let funded = SELECT_MIN + storage.commit_bundle() + above;
        let mut budget = WorkBudget::new(funded);
        let step = storage.evict_step(&mut budget, |_, _| true).unwrap();
        check_round(storage);
        assert_eq!(
            (
                step.visited,
                step.priced,
                step.commit,
                step.budget_exhausted,
                hand(storage)
            ),
            (1, 0, None, true, fits.slot_index() as u32),
            "{above} steps above the least: the hand's member takes the one visit and under six steps \
             are left, so the step prices no member. It ends the round and rests the hand on the \
             member published since: {step:?}"
        );
        let mut budget = WorkBudget::new(funded);
        let step = storage.evict_step(&mut budget, |_, _| true).unwrap();
        assert!(
            matches!(step.commit, Some(Commit::Evicted { victim, .. }) if victim == fits),
            "{above} steps above the least: the next step takes the one-unit member at the hand. A step \
             that started at the round's first member again would price none in every call: {step:?}"
        );
    }
    let scene = sized_members(&[2; 6], &[2], 4, 8);
    let storage = scene.storage;
    open(storage, &mut generous());
    let fits = publish(storage, named(PUBLISHED), u64::MAX, &body(1));
    publish(storage, named(PUBLISHED + 1), u64::MAX, &body(2));
    let mut budget = WorkBudget::new(SELECT_MIN + storage.commit_bundle() + PRICED_VISIT);
    let step = storage.evict_step(&mut budget, |_, _| true).unwrap();
    assert!(
        matches!(step.commit, Some(Commit::Evicted { victim, .. }) if victim == fits)
            && step.visited == 2,
        "control: six steps above the least fund one priced visit, and the round's own step takes the \
         member: {step:?}"
    );
}

/// One priced visit costs a visit and the comparison that prices its member.
const PRICED_VISIT: usize = SELECT_PER_VISIT + 1;

#[test]
fn a_round_stands_across_each_step_that_ends_on_its_budget_and_advanced_it() {
    let scene = sized_members(&[2; 6], &[2], 4, 8);
    let storage = scene.storage;
    let least = SELECT_MIN + storage.commit_bundle();
    let step = |above: usize| {
        let mut budget = WorkBudget::new(least + above);
        let step = storage.evict_step(&mut budget, |_, _| true).unwrap();
        check_round(storage);
        (
            step.visited,
            step.priced,
            step.budget_exhausted,
            step.beyond_allowance,
        )
    };
    assert_eq!(
        step(2 * PRICED_VISIT),
        (3, 2, true, false),
        "premise: the first step refuses the hand's member and prices two more, which leaves three of \
         the round's six members"
    );
    for n in 0..2 {
        publish(storage, named(PUBLISHED + n), u64::MAX, &body(2));
    }
    assert_eq!(
        step(3 * PRICED_VISIT),
        (3, 3, true, false),
        "the step funds three priced visits: it prices the round's last three members, and its visits \
         end at the first member published since"
    );
    assert_eq!(
        step(PRICED_VISIT),
        (2, 1, true, false),
        "the round stands behind a step that priced its own members: this step visits the hand's \
         member and the first member published since, and its visits end at the second"
    );
    assert_eq!(
        step(PRICED_VISIT),
        (2, 1, false, true),
        "the round stands behind a step that moved it: this step visits the hand's member and the \
         second member published since, and names the allowance. A round that either step before \
         it ended would start a pass over the eight members here"
    );
}

const SCENES: u64 = 512;

fn settle(
    (storage, seed): (Leaked, u64),
    (budget, per): (usize, usize),
    room: usize,
    linked: &mut Vec<(usize, usize, bool)>,
) {
    let mut idle = 0;
    let older = |linked: &[(usize, usize, bool)]| linked.len() - usize::from(linked.len() > 1);
    while linked[..older(linked)]
        .iter()
        .any(|&(_, units, leased)| units <= room && !leased)
    {
        let bound = linked.len().div_ceil(per) + 2;
        let mut work = WorkBudget::new(budget);
        let step = storage.evict_step(&mut work, |_, _| true).unwrap();
        check_round(storage);
        let Some(commit) = step.commit else {
            idle += 1;
            assert!(
                idle < bound,
                "seed {seed}: {idle} steps of {budget} took no member, and one that fits {room} units of \
                 room stands unleased ahead of the newest among (slot, units, leased) {linked:?}: {step:?}"
            );
            continue;
        };
        let Commit::Evicted { victim, .. } = commit else {
            panic!("seed {seed}: nothing refuses a commit in this scene: {commit:?}");
        };
        let taken = linked
            .iter()
            .position(|&(slot, ..)| slot == victim.slot_index())
            .unwrap_or_else(|| panic!("seed {seed}: the victim {victim:?} is no member"));
        assert!(
            taken < older(linked),
            "seed {seed}: the victim {victim:?} is the newest of {} members",
            linked.len()
        );
        let (_, units, leased) = linked.remove(taken);
        assert!(
            units <= room && !leased,
            "seed {seed}: the victim holds {units} units (leased: {leased}) at {room} units of room"
        );
        idle = 0;
        drain(storage);
        let domain = storage.domain_report().unwrap();
        assert_eq!(
            (domain.retired_units, domain.in_flight_units, domain.members),
            (6, 0, linked.len()),
            "seed {seed}: premise: the victim's units are back and the leases' six stay retired"
        );
    }
}

#[test]
fn every_member_that_fits_and_no_lease_holds_is_taken_within_one_pass_and_two_steps() {
    for seed in 0..SCENES {
        let pick = |index: u64, below: usize| (draw(seed, index) % below as u64) as usize;
        let room = 1 + pick(0, 2);
        let above = pick(1, 4 * PRICED_VISIT + 4);
        let (first, second) = (1 + pick(2, 12), pick(3, 13));
        let drawn: Vec<(usize, bool)> = (0..(first + second) as u64)
            .map(|n| (1 + pick(8 + 2 * n, 3), pick(9 + 2 * n, 4) == 0))
            .collect();
        let sizes: Vec<usize> = drawn[..first].iter().map(|&(units, _)| units).collect();
        let spare = drawn[first..].iter().map(|&(units, _)| units).sum();
        let mut scene = sized_members(&sizes, &[3, 3], room as u64 + 7, spare);
        let storage = scene.storage;
        let budget = SELECT_MIN + storage.commit_bundle() + above;
        let per = (above / PRICED_VISIT).max(1);
        let mut leases = Vec::new();
        let mut linked: Vec<(usize, usize, bool)> = (oldest_first(storage).into_iter())
            .zip(&drawn[..first])
            .map(|(slot, &(units, leased))| (slot, units, leased))
            .collect();
        for (name, &(_, leased)) in scene.names.iter().zip(&drawn[..first]) {
            if leased {
                leases.push(lookup(&mut scene.reader, name, RETRIES).unwrap());
            }
        }
        settle((storage, seed), (budget, per), room, &mut linked);
        let quiet = storage.evict_step(&mut generous(), |_, _| true).unwrap();
        check_round(storage);
        assert_eq!(
            quiet.commit, None,
            "seed {seed}: no member that fits is left unleased, so a step that funds every visit takes \
             none: {quiet:?}"
        );
        for (n, &(units, leased)) in drawn[first..].iter().enumerate() {
            let name = named(PUBLISHED + n as u32);
            let slot = publish(storage, name, u64::MAX, &body(units)).slot_index();
            if leased {
                leases.push(lookup(&mut scene.reader, &name, RETRIES).unwrap());
            }
            linked.push((slot, units, leased));
        }
        settle((storage, seed), (budget, per), room, &mut linked);
        drop(leases);
    }
}

/// A 16-unit volume with a retired allowance of 5 units: three one-unit members are the oldest, a two-unit member
/// follows them, and one-unit members fill the rest.
fn small_ahead_of_wide() -> (Leaked, Vec<u8>) {
    let marks = VolumeWatermarks {
        low_units: 12,
        min_free_slots: 1,
        retired_units: 5,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let two_units = crate::storage::IO_UNIT + 1;
    let fills = [2usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&[40], (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume(16 * crate::storage::IO_UNIT, 40);
    volume.maintenance = Some(marks);
    let config = StorageConfig {
        lease_limit: 64,
        body_cap: two_units,
        reader_limit: 8,
        volume,
        ..storage_config(40)
    };
    let storage: Leaked = Box::leak(Box::new(storage_from(
        &config,
        &index,
        TestPlatform::heap(PAGE),
    )));
    storage.platform.ticks(&[Some(1)]);
    for n in 101..=103 {
        publish(storage, key(n), u64::MAX, &[n; 100]);
    }
    publish(storage, key(WIDE), u64::MAX, &vec![0; two_units]);
    (storage, fill_big(storage))
}

#[test]
fn a_member_the_call_s_own_victims_keep_out_ends_the_stage_and_is_the_next_call_s_first_victim() {
    let (storage, behind) = small_ahead_of_wide();
    let wide = oldest_first(storage)[3];
    let (report, removed) = removals(storage, &mut generous());
    let ahead: Vec<u64> = (101..=103).map(|n| fingerprint(storage, n)).collect();
    assert_eq!(
        (removed, report.beyond_allowance, report.headroom.done),
        (ahead, true, true),
        "the call's three one-unit victims leave one unit of the allowance of 5, so the two-unit member \
         behind them is refused. It fits once they return, so the stage ends there and takes no member \
         from behind it: {report:?}"
    );
    assert_eq!(hand(storage), wide as u32);
    let (report, removed) = removals(storage, &mut generous());
    assert_eq!(
        removed,
        [WIDE, behind[0], behind[1]].map(|n| fingerprint(storage, n)),
        "the next call returns the three units and takes the two-unit member first: {report:?}"
    );
}

#[test]
fn a_wide_member_refused_beside_units_in_flight_is_taken_at_their_first_return_while_small_fills_go_on()
 {
    let (storage, _) = small_ahead_of_wide();
    let pin = || {
        let mut registration = storage.register().unwrap();
        std::mem::forget(registration.enter().unwrap());
        registration
    };
    let mut pins = VecDeque::new();
    for n in 101..=103 {
        pins.push_back(pin());
        let step = storage.evict_step(&mut generous(), |_, _| true).unwrap();
        assert!(
            matches!(step.commit, Some(Commit::Evicted { fingerprint: taken, .. }) if taken == fingerprint(storage, n)),
            "premise: each step takes the oldest one-unit member: {step:?}"
        );
    }
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (
            domain.retired_units,
            domain.in_flight_units,
            domain.retired_limit,
            hand(storage) as usize
        ),
        (3, 3, 5, oldest_first(storage)[0]),
        "premise: three one-unit victims are in flight, each behind a reader pinned ahead of it, and the \
         two-unit member is at the hand: {domain:?}"
    );
    let wide = fingerprint(storage, WIDE);
    let (mut taken, mut waits, mut filled) = (Vec::new(), Vec::new(), 150u8);
    for call in 0..12 {
        if call > 0 {
            drop(pins.pop_front());
        }
        pins.push_back(pin());
        let (report, removed) = removals(storage, &mut generous());
        waits.push(removed.is_empty() && report.beyond_allowance && report.headroom.done);
        let sizes: Vec<_> = (removed.iter())
            .map(|&removed| {
                if removed == wide {
                    "two units"
                } else {
                    "one unit"
                }
            })
            .collect();
        taken.push(sizes);
        if claim_big(storage).is_ok() {
            publish(storage, key(filled), u64::MAX, &[filled; 100]);
            filled += 1;
        }
    }
    assert_eq!(
        taken.iter().position(|sizes| sizes.contains(&"two units")),
        Some(1),
        "the second call returns the oldest victim's unit, which leaves two units of room, and takes the \
         two-unit member; victims of each call: {taken:?}"
    );
    assert!(
        waits[0],
        "three units in flight of 5 leave one unit of room, and the two-unit member fits once they return, \
         so the first call's stage waits for them with no victim: {taken:?}"
    );
    assert!(
        filled > 150,
        "premise: one-unit fills are admitted as units return"
    );
}

const STREAM_UNITS: usize = 16_384;
const STREAM_KEYS: u64 = 1_900;
const STREAM_REQUESTS: u64 = 400_000;
const STREAM_METADATA: usize = 48;
const STREAM_CLASSES: [(usize, usize); 4] = [(48, 8_192), (48, 15_743), (48, 241_011), (0, 8_076)];

fn splitmix(state: u64) -> u64 {
    let mut z = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn draw(stream: u64, index: u64) -> u64 {
    splitmix(splitmix((stream << 40).wrapping_add(index)) ^ splitmix(28))
}

fn stream_key(id: u64) -> [u8; 32] {
    let mut key = [0u8; 32];
    for (part, bytes) in key.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        *bytes = draw(8 + part as u64, id).to_le_bytes();
    }
    key
}

fn stream_class(id: u64) -> (usize, usize) {
    STREAM_CLASSES[(draw(4, id) % 4) as usize]
}

fn stream_config(marks: Option<VolumeWatermarks>) -> StorageConfig {
    let mut volume =
        crate::storage::test_volume(STREAM_UNITS * crate::storage::IO_UNIT, STREAM_UNITS);
    volume.maintenance = marks;
    volume.alloc_search_words = crate::storage::work_bound(STREAM_UNITS as u64, STREAM_UNITS, 64);
    StorageConfig {
        lease_limit: 64,
        body_cap: super::geometry::EXTENT_PAYLOAD as usize - STREAM_METADATA,
        metadata_cap: Some(STREAM_METADATA),
        engine_budget: 1 << 30,
        volume,
        ..storage_config(STREAM_UNITS)
    }
}

fn stream_fill(storage: &Storage<TestPlatform>, id: u64) -> bool {
    let (metadata, body) = stream_class(id);
    let Ok(mut allocation) = storage.reserve(Some(metadata), Some(body), &mut generous()) else {
        return false;
    };
    allocation.mark_written();
    let completed = match allocation.complete(stream_key(id), u64::MAX, &mut generous()) {
        Ok(completed) => completed,
        Err((_, error)) => panic!("complete: {error:?}"),
    };
    match completed.publish(TRIES, &mut generous()) {
        Ok(_) => true,
        Err((_, error)) => panic!("publish: {error:?}"),
    }
}

#[test]
fn a_refusal_the_call_s_own_victims_cause_ends_the_stage_so_uniform_gets_hit_at_the_volume_s_share()
{
    let unwatched = stream_config(None).validate().unwrap();
    let ceiling = VolumeWatermarks {
        low_units: unwatched.placeable_ceiling(),
        min_free_slots: 1,
        retired_units: 2 * unwatched.largest_geometry().total_units() + 1,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let low_units = (stream_config(Some(ceiling)).validate().unwrap())
        .structural_floor(1)
        .unwrap();
    let config = stream_config(Some(VolumeWatermarks {
        low_units,
        ..ceiling
    }));
    let validated = config.validate().unwrap();
    let units = |(metadata, body): (usize, usize)| {
        let layout = validated.layout(Some(metadata), Some(body)).unwrap();
        layout.units() as u64
    };
    assert_eq!(
        STREAM_CLASSES.map(units),
        [3, 4, 59, 2],
        "premise: the four classes charge 3, 4, 59 and 2 units"
    );
    let fills = [4usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&[STREAM_UNITS], (1, 1), 1)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    let mut reader = storage.register().unwrap();
    let (mut hits, mut refused) = (0u64, 0u64);
    for at in 0..STREAM_REQUESTS {
        let id = draw(2, at) % STREAM_KEYS;
        match lookup(&mut reader, &stream_key(id), RETRIES) {
            Ok(lease) => {
                drop(lease);
                hits += u64::from(at >= STREAM_REQUESTS / 2);
            }
            Err(LookupError::Missing) => refused += u64::from(!stream_fill(&storage, id)),
            Err(other) => panic!("lookup: {other:?}"),
        }
        open(&storage, &mut generous());
    }
    let population: u64 = (0..STREAM_KEYS).map(|id| units(stream_class(id))).sum();
    let later = STREAM_REQUESTS / 2;
    assert!(
        hits * population * 10 >= later * STREAM_UNITS as u64 * 9,
        "the later half hit {hits} of {later}, under nine tenths of the share the volume's {STREAM_UNITS} \
         units are of the keys' {population}; {refused} fills refused"
    );
}
