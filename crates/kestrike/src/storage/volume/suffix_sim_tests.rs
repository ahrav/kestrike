//! The production simulation of a tenure's mutation suffix over one shard's store double and one volume's simulated
//! media: every membership change of an open suffix is recorded before it moves a membership word or is refused
//! before its acknowledgment, the volume's delta writer lands each sealed block at its prefix unit ahead of the
//! checkpoint-unit commands, a removed slot waits for its REMOVE block's persistence while admission is open and
//! returns at zero rights once slot service observed admission closed, a pass whose snapshot members left through
//! recorded removals publishes, and the next takeover replays the checkpoint with the suffix over it, then certifies
//! the predecessor's suffix and opens its own; behind a crash that left a REMOVE block unwritten, a history of its
//! own shows the successor's warm load restoring that block's entry and reading its published bytes; and where a
//! removal's durable block at or above the certified end is damaged at rest after the removed entry's slot
//! returned, a second history shows the load taking that block for the unflushed tail: it is the last block the
//! tenure wrote and it fails its header check or its chunk checksum, so no block of the suffix that passes those
//! checks follows it. Where the removal was an eviction or a replacement, that load restores the entry, and a read of
//! the entry's key delivers nothing that is not the entry's own published bytes, also where a fill of another key took
//! its unit. Where it was an INVALIDATE whose coverage page is committed, the load omits the entry by the successor's
//! fenced coverage, and no read behind the load returns a byte of the invalidated version. In `suffix_failed_tail_tests`,
//! `a_failed_last_suffix_block_revives_no_invalidated_key_and_restores_an_evicted_or_replaced_entry` holds the key's
//! miss and that omission over a suffix whose records it builds itself. In `net::takeover_history_tests::failed_tail`,
//! `no_tenure_behind_a_failed_last_block_serves_a_version_its_acknowledged_invalidate_covers` holds both behind an
//! INVALIDATE that an owner acknowledged, with the blocks of a fill and a replacement failing beside the REMOVE's. Here
//! the REMOVE that `Storage::invalidate` records stands alone in the block at the cut, the entry's unit returned ahead
//! of the damage, and each root draws the damaged sectors and the certified end. A third history lands a tenure's
//! block behind its successor's warm load, with the bytes of the write the device held through the tenure's loss:
//! the successor refills and evicts the block's key in its own suffix, and the next warm load applies no insert of
//! the late block. Three more histories land a write attempt that a tenure's device recorded again behind its
//! successor's load: the tenure's last suffix block, which changes nothing the successor holds; a block of its
//! suffix over a block the successor's own suffix has written since, from which a later load applies no record; and
//! a unit of one of its checkpoints over a unit the successor's own checkpoint has written since, from which a later
//! load takes no row. Each of these three opens its successor's suffix through the checked opening, under the least
//! bounds the production admission takes over the layout's delta region; the history of the late block that the
//! next load does not apply opens its successor's suffix under bounds that admission refuses.

use super::super::super::checkpoint::tests::{
    open_loaded, open_loaded_under_refused_bounds, open_suffix, open_suffix_under_refused_bounds,
    suffix_step, suffix_step_under_refused_bounds,
};
use super::super::super::checkpoint::{
    LostTries, PossiblyNamed, SUBMITTED, StagedCheckpoint, SuffixBounds, SuffixDue, SuffixLimits,
};
use super::super::super::claim_exit_tests::{FREE, RETIRED, conserved_after_service, conserved_at};
use super::super::super::device::sim::{Fault, SimControl};
use super::super::super::device::{DeviceStatus, Disk, Operation};
use super::super::super::gate::GateError;
use super::super::super::ledger::EngineBudget;
use super::super::super::lookup::LookupError;
use super::super::super::lookup_tests::lookup;
use super::super::super::owner_fixture::captured_writes_from;
use super::super::super::publication::FillPublishError;
use super::super::super::publication_tests::drain as serve;
use super::super::super::publish_tests::key;
use super::super::super::record::Crc32c;
use super::super::super::recovery::capture_tests::drain;
use super::super::super::recovery::checkpoint::Checkpoint;
use super::super::super::recovery::delta::{Cause, Record};
use super::super::super::recovery::suffix::{SuffixBacklog, SuffixLog, SuffixShort};
use super::super::super::recovery::suffix_tests::take;
use super::super::super::recovery::{LSN_SHIFT, position};
use super::super::super::store_tests::{client, shard};
use super::super::super::test_platform::{IN_SAMPLE, TestPlatform};
use super::super::super::volume_fixture::{Device, ample_io, arena_with, read_back};
use super::super::super::{
    AllocationId, BeginError, CacheVersion, HeaderMismatch, IO_UNIT, MetadataOutcome, ReadStatus,
    ReserveError, SlotState, Storage,
};
use super::super::bootstrap_tests::submitted;
use super::super::checkpoint::{UnitDone, UnitRefused};
use super::super::metadata::{JOURNAL, Target};
use super::sim_tests::{
    SUFFIX_LIMITS, acknowledged_invalidation, cold, cold_under, layout, load, predecessor_session,
    prefix, shard_store_with, storage, takeover, tenure,
};
use super::tests::{live, read_or_miss, resident, tick, units};
use crate::failover::records::{Ancestry, Layout, NamedCheckpoint, ShardRecord, Suffix};
use crate::failover::restart::tests as restart_tests;
use crate::failover::retire::Target as Own;
use crate::failover::takeover::tests::{Card, a_holds_c_registered, c_host, c_pair, stored_c};
use crate::storage::budget::WorkBudget;
use crate::storage::store::sim::{Arm, Shared};

/// The first prefix unit of [`layout`]'s delta region: `9 + K·S`.
const DELTA: u64 = crate::failover::records::FIRST_SLOT_UNIT + 3 * 3;

/// Opens `storage`'s suffix log under `session` over `[0, 16)` of `layout`'s delta region, as a tenure does once its
/// store records that suffix, so the changes a required log refuses are recorded.
pub(super) fn record_changes(storage: &Storage<TestPlatform>, session: u64, layout: &Layout) {
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let open = (SUFFIX_LIMITS, layout);
    let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), open, own, 0));
    assert_eq!(opened, Ok(true));
}

/// Ticks until the suffix holds no record and its last write's result was given to the log.
pub(super) fn settle<D: Disk>(
    storage: &Storage<TestPlatform>,
    volume: &mut super::super::Volume<'_, '_, TestPlatform, D>,
    control: &SimControl,
) {
    for _ in 0..256 {
        // Read under the mutex directly, so the probe republishes no due time the stage should have published.
        let idle = storage.pool().capture_lock().unwrap().suffix.idle();
        if idle && volume.metadata.delta.is_none() {
            return;
        }
        tick(volume, control);
    }
    panic!("the suffix drains");
}

/// The bytes `key` serves, or `None` when it misses.
fn served<'s, D: Disk>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut super::super::Volume<'s, '_, TestPlatform, D>,
    control: &SimControl,
    key: &[u8; 32],
) -> Option<Vec<u8>> {
    let mut reader = storage.register().unwrap();
    read_or_miss(&mut reader, volume, control, key)
}

/// Publishes a fill of `key` with `body`, then services both shards' fill tables so departed fills free their rows
/// whichever shard the key routes to.
pub(super) fn publish<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    key: &[u8; 32],
    body: &[u8],
) -> Result<super::super::super::lease::ExtentLease<'s, TestPlatform>, FillPublishError> {
    let published = super::super::super::publication_tests::publish(storage, dev, key, body);
    for shard in 0..2 {
        let mut budget = WorkBudget::new(1 << 20);
        storage
            .service_fills(crate::index::ShardIndex(shard), 8, &mut budget)
            .unwrap();
    }
    published
}

/// The bytes a fill of `key` with `body` stores.
fn bytes(key: &[u8; 32], body: &[u8]) -> Vec<u8> {
    [&key[..4], body].concat()
}

/// The device starts of the delta writes `control` saw, as prefix units.
fn delta_units(control: &SimControl) -> Vec<u64> {
    (submitted(control, Operation::Write).into_iter())
        .map(|(_, start)| start / IO_UNIT as u64)
        .filter(|unit| (DELTA..prefix()).contains(unit))
        .collect()
}

/// The records of the block of LSN `lsn` as the media holds it under the predecessor's session.
fn block_records(device: &SimControl, lsn: u64) -> Vec<Record> {
    let media = device.shared_media();
    let media = media.borrow();
    let unit = (DELTA + lsn) as usize;
    super::sim_tests::block_records_at(&media, unit, predecessor_session().get(), lsn)
}

/// Every record of the blocks `[0, head)` on the media, in LSN order.
fn media_records(device: &SimControl, head: u64) -> Vec<Record> {
    (0..head)
        .flat_map(|lsn| block_records(device, lsn))
        .collect()
}

/// What the suffix shows of recorded removals: the pool's tail (one past the position of the last recorded
/// removal, zero while none is recorded), the log's head LSN, and whether the log holds no record.
fn log(storage: &Storage<TestPlatform>) -> (u64, u64, bool) {
    let pool = storage.pool();
    let capture = pool.capture_lock().unwrap();
    let tail = pool.suffix_tail.load(std::sync::atomic::Ordering::Relaxed);
    (tail, capture.suffix.head(), capture.suffix.idle())
}

/// A tenure with `key(1)` published, its INSERT durable and the suffix settled with no removal recorded. Returns
/// the log's head and the delta units written so far.
fn one_resident<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::super::super::device::BufferArena<TestPlatform>,
) -> (Device<'s, 'a>, u64, Vec<u64>) {
    let mut dev = tenure(storage, buffers, 16);
    drop(publish(storage, &mut dev, &key(1), &[1; 40]).unwrap());
    settle(storage, &mut dev.volume, &dev.control);
    let (tail, head, idle) = log(storage);
    let written = delta_units(&dev.control);
    assert!(head >= 1 && tail == 0 && idle, "{:?}", (tail, head, idle));
    assert_eq!(written, (DELTA..DELTA + head).collect::<Vec<_>>());
    let records = media_records(&dev.control, head);
    assert!(matches!(records[..], [Record::Insert(_)]), "{records:?}");
    (dev, head, written)
}

/// Publishes a fill of `key(n)` whose deadline is `expires` ticks, then services the fill tables.
pub(super) fn expiring<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    n: u8,
    expires: u64,
) -> super::super::super::lease::ExtentLease<'s, TestPlatform> {
    use super::super::super::publish_tests::{TRIES, budget};
    let fill = super::super::super::publication_tests::filled(storage, dev, &key(n), &[n; 40]);
    let lease = fill
        .publish(&mut dev.volume, expires, TRIES, &mut budget())
        .unwrap();
    serve(storage);
    lease
}

/// Ticks at most eight times and reads the journal cell behind each tick. At the first reading that holds the
/// command of the block of LSN `lsn` submitted, returns the token of the last write the device accepted at that
/// command's own place. A command that a full command table or device queue refused stays staged with its buffer and
/// is no such reading. Returns `None` when none of the eight readings holds the command submitted; a tick can stage
/// the command and clear it ahead of its reading, where its submit is refused for another reason.
///
/// # Panics
///
/// When the journal cell holds the block's command submitted and the capture overflowed or holds no write at the
/// command's place. An overflowed capture can lack that write and hold an older one at the same place.
pub(in crate::storage::volume) fn first_write(
    dev: &mut Device<'_, '_>,
    lsn: u64,
) -> Option<super::super::super::device::CommandToken> {
    for _ in 0..8 {
        tick(&mut dev.volume, &dev.control);
        let place = (dev.volume.metadata.commands[JOURNAL].as_ref())
            .filter(|command| command.target == Target::Delta(lsn) && command.outstanding())
            .map(|command| command.recorded.range.start());
        if let Some(place) = place {
            let own = captured_writes_from(&dev.control.capture(), place)
                .filter(|(_, device)| device.start() == place)
                .last();
            return Some(
                own.expect("the capture holds the submitted command's write")
                    .0,
            );
        }
    }
    None
}

/// [`one_resident`] with its object's removal recorded in the log's head block, which no command writes yet. Returns
/// that block's LSN.
fn removal_recorded<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::super::super::device::BufferArena<TestPlatform>,
) -> (Device<'s, 'a>, u64) {
    let (dev, head, _) = one_resident(storage, buffers);
    let removed = storage.invalidate(&key(1), 4, &mut WorkBudget::new(1 << 20));
    assert!(
        removed.unwrap().removed.is_some(),
        "premise: the log's head block records the removal"
    );
    (dev, head)
}

/// A full device queue refuses the first submit of a removal's block, which leaves the command staged while the
/// capture's last write is still the earlier block's. The token is that of the block's own write, which the device
/// accepted behind the refusal.
#[test]
fn first_write_returns_the_block_s_own_write_behind_a_busy_refusal() {
    use super::super::super::device::sim::Origin;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut dev, head) = removal_recorded(&storage, &buffers);
    let earlier = submitted(&dev.control, Operation::Write).len();
    (dev.control).refuse_next(super::super::volume_tests::queue_full());
    let token = first_write(&mut dev, head).expect("the block's write is submitted");
    assert_eq!(
        dev.control.refused(Origin::Script),
        1,
        "premise: the device refused a submit ahead of the write"
    );
    assert_eq!(
        submitted(&dev.control, Operation::Write)[earlier..],
        [(token, (DELTA + head) * IO_UNIT as u64)],
        "the token names the one write accepted behind the call, at the block's own unit"
    );
}

/// While a block's write is at the device, the device accepts a fill's write at another place, which is then the
/// capture's last. The token stays that of the block's own write.
#[test]
fn first_write_returns_the_block_s_own_write_ahead_of_a_later_one_at_another_place() {
    use super::super::super::publication_tests::reserved;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut dev, head) = removal_recorded(&storage, &buffers);
    let own = first_write(&mut dev, head).expect("the block's write is submitted");
    dev.control.hold(own);
    let payload = bytes(&key(2), &[2; 40]);
    let mut fill = reserved(&storage, &key(2), &[2; 40]).expect("a fill");
    let taken = fill.receive(&mut dev.volume, &payload, &mut ample_io());
    assert_eq!(taken, Ok(payload.len()));
    let writes = submitted(&dev.control, Operation::Write);
    let unit = (DELTA + head) * IO_UNIT as u64;
    assert!(
        matches!(writes[..], [.., (token, start), (_, later)] if token == own && start == unit && later != unit),
        "premise: the device accepted the fill's write behind the block's, at another place"
    );
    assert_eq!(first_write(&mut dev, head), Some(own));
}

/// A block's first write fails, and the device accepts its second at the same unit behind the capture's bound. The
/// capture's last write at that unit is then the failed one, and `first_write` refuses the capture.
#[test]
fn first_write_refuses_a_capture_that_dropped_the_block_s_own_write() {
    use super::super::super::attempt_tests::refusal;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut dev, head) = removal_recorded(&storage, &buffers);
    fail_first_write(&mut dev, head);
    let accepted = dev.control.accepted(Operation::Write);
    (dev.control).set_capture_bound(dev.control.capture().events.len());
    assert_eq!(
        refusal(|| first_write(&mut dev, head)),
        "the device's capture overflowed"
    );
    let last = submitted(&dev.control, Operation::Write).pop();
    assert_eq!(
        (
            dev.control.accepted(Operation::Write),
            last.map(|(_, start)| start)
        ),
        (accepted + 1, Some((DELTA + head) * IO_UNIT as u64)),
        "premise: the device accepted the block's second write, and the last one the capture holds is the failed \
         one at the same unit"
    );
}

/// Ticks until the block of LSN `lsn` is submitted, then faults that first write.
pub(super) fn fail_first_write(dev: &mut Device<'_, '_>, lsn: u64) {
    let Some(token) = first_write(dev, lsn) else {
        panic!("the block of LSN {lsn} was submitted");
    };
    dev.control
        .fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
}

/// Ticks while the metadata is `Open`, at most 256 times, and faults the first `fail` writes of the block of LSN
/// `lsn` while each is pending. Returns the writes of that block the device saw, none of which preceded the call.
fn fault_block_writes(dev: &mut Device<'_, '_>, lsn: u64, fail: usize) -> usize {
    let mut seen = 0;
    for _ in 0..256 {
        if dev.volume.metadata_outcome() != MetadataOutcome::Open {
            break;
        }
        tick(&mut dev.volume, &dev.control);
        let writes: Vec<_> = (submitted(&dev.control, Operation::Write).into_iter())
            .filter(|&(_, start)| start / IO_UNIT as u64 == DELTA + lsn)
            .collect();
        for &(token, _) in writes[seen..].iter().take(fail.saturating_sub(seen)) {
            dev.control
                .fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
        }
        seen = writes.len();
    }
    seen
}

/// `storage` with the words an attach of the predecessor's session publishes: its pair, [`layout`] as the layout
/// the attach bound, and the `Atomic` verdict behind both.
fn atomic(storage: Storage<TestPlatform>) -> Storage<TestPlatform> {
    let verdict = super::super::super::device::BlockWrite::Atomic;
    storage
        .set_attached_pair((shard(), predecessor_session().get()))
        .unwrap();
    storage.set_attached_layout(layout()).unwrap();
    storage.set_block_write(verdict).unwrap();
    storage
}

/// REFUSE-BEFORE-ACK on the fill and removal paths: a fill whose record the suffix refuses at its reserved end
/// returns `History`, which followers see as object pressure, and publishes nothing, moves no membership word and
/// leaves the log as it was; a removal the suffix refuses returns `History` and the entry still serves; an
/// extension admits both. The refused fill's slot is retired with `ABANDONED`, the tables pass the
/// conservation judge, and one service pass frees the slot.
#[test]
fn a_refused_append_refuses_the_fill_or_removal_before_acknowledgment_and_changes_nothing() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 1);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    settle(&storage, &mut dev.volume, &dev.control);
    let pool = storage.pool();
    let words = || {
        (
            pool.insert_step.load(std::sync::atomic::Ordering::Relaxed),
            pool.eligible.load(std::sync::atomic::Ordering::Relaxed),
            pool.suffix_tail.load(std::sync::atomic::Ordering::Relaxed),
            format!("{:?}", storage.with_suffix(|log| log.recorded())),
            storage.with_suffix(|log| (log.head(), log.idle(), log.pending(), log.durable())),
        )
    };
    let before = words();
    let slot = super::super::super::writable_tests::next_slot(&storage, &key(2));
    assert_eq!(
        publish(&storage, &mut dev, &key(2), &[2; 40]).err(),
        Some(FillPublishError::History(SuffixShort::Room))
    );
    assert_eq!(words(), before, "the refused fill changed nothing");
    conserved_at(&storage, slot, RETIRED);
    assert_eq!(
        served(&storage, &mut dev.volume, &dev.control, &key(2)),
        None
    );
    conserved_after_service(&storage, slot, FREE);
    let mut budget = WorkBudget::new(1 << 20);
    assert_eq!(
        storage.invalidate(&key(1), 4, &mut budget).err(),
        Some(super::super::super::InvalidateError::History)
    );
    assert_eq!(words(), before, "the refused removal changed nothing");
    storage.with_suffix(|log| log.extend(4)).unwrap();
    // With no clock sample the record cannot take its time, so the removal refuses `History` and changes nothing.
    storage.platform.ticks(&[None]);
    let before = words();
    assert_eq!(
        storage.invalidate(&key(1), 4, &mut budget).err(),
        Some(super::super::super::InvalidateError::History)
    );
    assert_eq!(words(), before, "the clockless removal changed nothing");
    storage.platform.ticks(&[Some(1)]);
    assert_eq!(
        served(&storage, &mut dev.volume, &dev.control, &key(1)),
        Some(bytes(&key(1), &[1; 40])),
        "the entry whose removal was refused still serves"
    );
    drop(publish(&storage, &mut dev, &key(2), &[2; 40]).unwrap());
    assert!(
        storage
            .invalidate(&key(1), 4, &mut budget)
            .unwrap()
            .removed
            .is_some()
    );
    assert_eq!(
        served(&storage, &mut dev.volume, &dev.control, &key(1)),
        None
    );
}

/// HOLD-UNTIL-DURABLE: the delta writer lands each sealed block at its prefix unit ahead of a checkpoint-unit
/// command, a block sealed by a capture start between ticks takes the journal cell before the capture's own unit
/// writes, a failed write keeps its block and the next stage resends it to the same unit, and an invalidated slot's
/// units return only once its REMOVE block persisted and the tick published the durable prefix.
#[test]
fn a_removed_slot_returns_only_after_its_remove_block_persisted_and_a_failed_write_resends_it() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let written = delta_units(&dev.control);
    assert!(!written.is_empty(), "the insert's block was written");
    assert_eq!(
        written,
        (0..written.len() as u64)
            .map(|lsn| DELTA + lsn)
            .collect::<Vec<_>>()
    );
    let durable = storage.with_suffix(|log| log.durable()).unwrap();
    assert_eq!(durable, written.len() as u64);
    let prefix = || (dev.volume.journal_words.prefix).load(std::sync::atomic::Ordering::Acquire);
    assert_eq!(prefix(), durable, "the tick published the durable prefix");
    let free = units(&storage).0;

    // The REMOVE's block: its first write fails and the next stage resends it.
    let mut budget = WorkBudget::new(1 << 20);
    assert!(
        storage
            .invalidate(&key(1), 4, &mut budget)
            .unwrap()
            .removed
            .is_some()
    );
    let remove = durable;
    fail_first_write(&mut dev, remove);
    // Until the resent block persists, service keeps the slot and the prefix stays below the REMOVE's LSN.
    let mut held = 0;
    while prefix() == remove {
        serve(&storage);
        assert_eq!(
            units(&storage).0,
            free,
            "the slot waits for its REMOVE block"
        );
        held += 1;
        assert!(held < 64, "the resent block persists");
        tick(&mut dev.volume, &dev.control);
    }
    assert!(
        held >= 2,
        "service ran while the block failed and while it was resent"
    );
    settle(&storage, &mut dev.volume, &dev.control);
    let units_written = delta_units(&dev.control);
    assert_eq!(
        units_written[written.len()..],
        [DELTA + remove, DELTA + remove],
        "the failed block was resent to its own unit"
    );
    let records = block_records(&dev.control, remove);
    assert!(
        matches!(records[..], [Record::Remove { identity, cause: Cause::Invalidate }] if identity.key == key(1)),
        "{records:?}"
    );
    assert_eq!(prefix(), remove + 1);
    serve(&storage);
    assert!(
        units(&storage).0 > free,
        "the slot returned once its block persisted"
    );

    // A FILL replacing a live key records one REPLACE; the incumbent's units wait for that block, whose
    // first write fails, and return once it persisted.
    drop(publish(&storage, &mut dev, &key(3), &[3; 40]).unwrap());
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let replace = storage.with_suffix(|log| log.head()).unwrap();
    drop(publish(&storage, &mut dev, &key(3), &[0x33; 40]).unwrap());
    serve(&storage);
    let replaced = units(&storage).0;
    fail_first_write(&mut dev, replace);
    for pass in 0.. {
        if prefix() > replace {
            break;
        }
        assert!(pass < 64, "the resent REPLACE block persists");
        serve(&storage);
        assert_eq!(
            units(&storage).0,
            replaced,
            "the incumbent waits for its REPLACE block"
        );
        tick(&mut dev.volume, &dev.control);
    }
    assert!(matches!(
        block_records(&dev.control, replace)[..],
        [Record::Replace { old, .. }] if old.key == key(3)
    ));
    serve(&storage);
    assert!(
        units(&storage).0 > replaced,
        "the incumbent returned once its block persisted"
    );

    // A capture start seals the open block between ticks; the capture's unit write waits behind it.
    drop(publish(&storage, &mut dev, &key(2), &[2; 40]).unwrap());
    storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(&storage);
    let session = predecessor_session().get();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), None);
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: 9,
    };
    let mut stage = StagedCheckpoint::new(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        &mut possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    // Read under the mutex directly, so no accessor republishes the due time the capture start stored.
    assert!(storage.pool().capture_lock().unwrap().suffix.pending());
    settle(&storage, &mut dev.volume, &dev.control);
    dev.volume
        .stage_unit_write(&possible, &mut stage, 0)
        .unwrap();
    let done = (0..64).find_map(|_| {
        tick(&mut dev.volume, &dev.control);
        dev.volume.take_unit()
    });
    assert_eq!(
        done,
        Some(UnitDone::Written {
            slot: stage.slot(),
            unit: 0,
            count: 1
        })
    );
}

/// A pass whose snapshot member left through a recorded
/// invalidation stays publishable and its checkpoint names the member; after host loss the takeover's warm load
/// replays the checkpoint with the suffix over it, so the invalidated entry misses, the replaced key serves its new
/// bytes, a fill after the pass serves and an untouched member serves. The successor then certifies the
/// predecessor's suffix to the end its load read whole, records its own suffix from the predecessor's end and opens
/// its log, and a removal it records persists and is certified by the store step; its warm install required the
/// log, so a removal before the open refuses `History`. With a suffix the tenure never required, the same
/// invalidation makes the pass unpublishable.
#[test]
fn a_pass_with_a_recorded_removal_publishes_and_the_takeover_replays_the_suffix_over_it() {
    replayed_by_the_takeover(false);

    let session = predecessor_session().get();
    let storage = super::sim_tests::storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    for n in 1..=2 {
        drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    storage.start_capture(1024, true, 1024).unwrap();
    let counter = storage.pool().capture_lock().unwrap().counter();
    let mut budget = WorkBudget::new(1 << 20);
    assert!(
        storage
            .invalidate(&key(2), 4, &mut budget)
            .unwrap()
            .removed
            .is_some()
    );
    let _ = drain(&storage);
    assert_eq!(
        storage.cut_intact((shard(), session), counter).err(),
        Some(super::super::super::recovery::CaptureError::Released),
        "with a suffix the tenure never required, the invalidation of a snapshot member makes the pass unpublishable"
    );
}

#[test]
fn an_owner_lost_behind_a_store_step_of_unknown_outcome_leaves_a_record_whose_warm_load_serves_every_acknowledged_change()
 {
    replayed_by_the_takeover(true);
}

fn replayed_by_the_takeover(lost: bool) {
    use super::super::super::checkpoint::WriteRefused;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let store = dev.control.shared_media();
    for n in 1..=3 {
        drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    let session = predecessor_session().get();
    storage.start_capture(1024, true, 1024).unwrap();
    let counter = storage.pool().capture_lock().unwrap().counter();
    let mut budget = WorkBudget::new(1 << 20);
    assert!(
        storage
            .invalidate(&key(2), 4, &mut budget)
            .unwrap()
            .removed
            .is_some()
    );
    let entries = drain(&storage);
    assert_eq!(entries.len(), 3, "the side list keeps the removed member");
    let proof = storage
        .cut_intact((shard(), session), counter)
        .expect("a recorded removal keeps the pass publishable");
    let cut = proof.cut();
    assert!(cut > 0, "the inserts lie below the cut");
    drop(publish(&storage, &mut dev, &key(4), &[4; 40]).unwrap());
    let replaced = publish(&storage, &mut dev, &key(1), &[0x11; 40]).unwrap();
    drop(replaced);
    assert_eq!(
        (storage.cut_intact((shard(), session), counter)).map(|proof| proof.cut()),
        Ok(cut),
        "a recorded replacement of a snapshot member keeps the pass publishable"
    );
    settle(&storage, &mut dev.volume, &dev.control);
    let durable = storage.with_suffix(|log| log.durable()).unwrap();
    assert!(durable > cut);
    let after: Vec<Record> = (cut..durable)
        .flat_map(|lsn| block_records(&dev.control, lsn))
        .collect();
    assert!(
        after.iter().any(|record| matches!(record,
            Record::Replace { old, new, .. } if old.key == key(1) && new.key == key(1))),
        "the replacement is one REPLACE record: {after:?}"
    );
    assert!(
        after.iter().any(|record| matches!(record,
            Record::Remove { identity, cause: Cause::Invalidate } if identity.key == key(2))),
        "{after:?}"
    );
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: counter,
    };
    let mut stage = StagedCheckpoint::new(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        &mut possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    for unit in 0..stage.units().len() as u32 {
        dev.volume
            .stage_unit_write(&possible, &mut stage, unit)
            .unwrap();
        let done = (0..64).find_map(|_| {
            tick(&mut dev.volume, &dev.control);
            dev.volume.take_unit()
        });
        let slot = stage.slot();
        assert_eq!(
            done,
            Some(UnitDone::Written {
                slot,
                unit,
                count: 1
            })
        );
        dev.volume.stage_unit_read(&possible, (slot, unit)).unwrap();
        let done = (0..64).find_map(|_| {
            tick(&mut dev.volume, &dev.control);
            dev.volume.take_unit_for(&mut stage)
        });
        assert_eq!(
            done,
            Some(UnitDone::Read {
                slot,
                unit,
                count: 1
            })
        );
    }
    let predecessor = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    // The predecessor publishes the pass over its record: the cut is the proof's and its suffix, ending above the
    // cut, stays in the ancestry.
    let records = shard_store_with(named(), false, 4, (0, &[predecessor]));
    let mut host = client(&records);
    let read = host
        .read::<ShardRecord>(super::super::super::store::Key::Shard(shard()))
        .unwrap();
    let target = Own::of(read.value());
    let published = super::super::super::checkpoint::publish(
        &mut host,
        &mut possible,
        &read,
        (target, Some(named())),
        (&proof, storage.capture_epoch()),
        &mut stage,
    )
    .expect("a pass whose snapshot member left through a recorded removal publishes");
    assert_eq!(
        (published.value().cut, published.value().ancestry.as_slice()),
        (cut, &[predecessor][..])
    );
    assert_eq!(published.value().checkpoint, Some(stage.named()));
    let named = stage.named();
    let mut reserved = predecessor.end;
    if lost {
        let unwritten = Record::Remove {
            identity: super::super::super::recovery::delta::Identity {
                key: key(9),
                allocation: 1,
                session,
                version: 1,
            },
            cause: Cause::Evict,
        };
        let sealed = storage.with_suffix(|log| {
            log.append(1, &unwritten).unwrap();
            log.seal_cut();
            (log.head(), log.durable())
        });
        assert_eq!(
            sealed,
            Ok((durable + 1, durable)),
            "premise: one sealed block stands unwritten above the durable prefix"
        );
        let bounds = SuffixBounds {
            limits: SUFFIX_LIMITS,
            step: 16,
            margin: 16,
        };
        records.schedule(Arm::Timeout { commit: true });
        let (refused, _) = suffix_step_under_refused_bounds(
            &mut host,
            &mut possible,
            (published, target),
            &storage,
            bounds,
        );
        assert!(
            matches!(refused, Err(WriteRefused::Store(_))),
            "{refused:?}"
        );
        reserved = 22;
        assert_eq!(
            restart_tests::shard_now(&records).ancestry.as_slice(),
            [Suffix {
                certified: durable,
                end: reserved,
                ..predecessor
            }],
            "the store applied one write of both ends: the durable prefix, below the unwritten block, and head + 16 \
             cut at the region's 22 blocks"
        );
        assert_eq!(
            storage.with_suffix(|log| log.recorded()),
            Ok(predecessor),
            "the log takes neither end of a write the store left unknown"
        );
    }
    drop(dev);
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    takeover(
        &records,
        &store,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            live(storage, volume);
            let hit = |volume: &mut _, n: u8| served(storage, volume, control, &key(n));
            let mut budget = WorkBudget::new(1 << 20);
            assert_eq!(
                storage.invalidate(&key(3), 4, &mut budget).err(),
                Some(super::super::super::InvalidateError::History),
                "the required suffix refuses a removal before it opens"
            );
            assert_eq!(
                hit(volume, 1),
                Some(bytes(&key(1), &[0x11; 40])),
                "the REPLACE applies"
            );
            assert_eq!(
                hit(volume, 2),
                None,
                "the recorded REMOVE excludes the checkpoint's member"
            );
            assert_eq!(hit(volume, 3), Some(bytes(&key(3), &[3; 40])));
            assert_eq!(
                hit(volume, 4),
                Some(bytes(&key(4), &[4; 40])),
                "the INSERT after the cut applies"
            );

            // The successor certifies the predecessor's suffix, records its own and opens its log.
            let ends = (volume.certified()).expect("the load committed");
            let raised: &[(u64, u64)] = match lost {
                true => &[],
                false => &[(session, durable)],
            };
            assert_eq!(
                ends.as_slice(),
                raised,
                "the load read the predecessor's blocks whole to its hole, the end the lost step's write certified"
            );
            let successor = volume.authority.session().get();
            let mut host = client(&records);
            let mut possible = PossiblyNamed::new((shard(), successor), layout(), Some(named));
            let read = host
                .read::<ShardRecord>(super::super::super::store::Key::Shard(shard()))
                .unwrap();
            let own = Own::of(read.value());
            let bounds = SuffixBounds {
                limits: SUFFIX_LIMITS,
                step: 2,
                margin: 1,
            };
            let (read, opened) = open_loaded_under_refused_bounds(
                &mut host,
                &mut possible,
                (read, own),
                (storage, &ends),
                bounds,
            )
            .0
            .unwrap();
            assert!(opened);
            let mine = Suffix {
                session: successor,
                start: reserved,
                certified: reserved,
                end: reserved + 2,
            };
            assert_eq!(
                read.value().ancestry.as_slice(),
                [
                    Suffix {
                        certified: durable,
                        end: reserved,
                        ..predecessor
                    },
                    mine
                ]
            );
            assert_eq!(storage.with_suffix(|log| log.recorded()), Ok(mine));
            if lost {
                return;
            }

            // A removal in the successor's tenure is recorded, written at its unit and certified by the store step.
            let mut budget = WorkBudget::new(1 << 20);
            assert!(
                storage
                    .invalidate(&key(3), 4, &mut budget)
                    .unwrap()
                    .removed
                    .is_some()
            );
            settle(storage, volume, control);
            assert_eq!(storage.with_suffix(|log| log.durable()), Ok(17));
            assert!(
                delta_units(control).contains(&(DELTA + 16)),
                "LSN 16 lies at unit 16 mod 22 of the region"
            );
            let (read, due) = suffix_step_under_refused_bounds(
                &mut host,
                &mut possible,
                (read, own),
                storage,
                bounds,
            );
            let read = read.unwrap();
            assert_eq!(due, Some(SuffixDue::default()));
            assert_eq!(read.value().ancestry.as_slice()[1].certified, 17);
            // The head near the reserved end: the store records the extension first, and the log admits only up to
            // what the store committed.
            let identity = |n: u8| super::super::super::recovery::delta::Identity {
                key: key(n),
                allocation: 1,
                session: successor,
                version: 1,
            };
            storage
                .with_suffix(|log| {
                    let remove = Record::Remove {
                        identity: identity(9),
                        cause: Cause::Evict,
                    };
                    log.append(1, &remove).unwrap();
                    log.seal_cut();
                    assert!(log.needs_extension(bounds.margin));
                })
                .unwrap();
            let head = storage.with_suffix(|log| log.head()).unwrap();
            let read = suffix_step_under_refused_bounds(
                &mut host,
                &mut possible,
                (read, own),
                storage,
                bounds,
            )
            .0
            .unwrap();
            assert_eq!(read.value().ancestry.as_slice()[1].end, head + bounds.step);
            assert_eq!(
                storage.with_suffix(|log| log.recorded().end),
                Ok(head + bounds.step),
                "the log's reserved end is the store's"
            );
        },
    );
}

/// A recorded removal keeps its pass publishable only under the capture epoch the pass started in: the proof publishes
/// under that epoch and refuses `Replaced` at a Publish under a later one, naming nothing, and once a wholesale
/// replacement advances the storage's epoch the same pass refuses `Replaced` at its proof, whatever the suffix recorded.
#[test]
fn a_recorded_removal_keeps_its_pass_publishable_only_under_the_capture_epoch_it_started_in() {
    use super::super::super::checkpoint::tests::{SESSION, published_capture};
    use super::super::super::checkpoint::{CaptureEpoch, WriteRefused};
    use super::super::super::recovery::CaptureError;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    for n in 1..=3 {
        drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    let tenure = (shard(), SESSION);
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    let mut budget = WorkBudget::new(1 << 20);
    assert!(
        storage
            .invalidate(&key(2), 4, &mut budget)
            .unwrap()
            .removed
            .is_some()
    );
    let entries = drain(&storage);
    assert_eq!(entries.len(), 3, "the side list keeps the removed member");
    let proof = storage
        .cut_intact(tenure, counter)
        .expect("a recorded removal keeps the pass publishable");
    let epoch = storage.capture_epoch();
    assert_eq!(proof.epoch(), epoch);
    assert_eq!(
        published_capture(&entries, (&proof, CaptureEpoch(epoch.0 + 1))),
        (Err(WriteRefused::Replaced), None),
        "a proof of an earlier epoch publishes nothing though its removal was recorded"
    );
    let (published, named) = published_capture(&entries, (&proof, epoch));
    assert_eq!(published, Ok(()));
    assert_eq!(named.map(|ck| ck.capture), Some(counter));
    // A recorded removal of a member the walk already passed keeps the pass provable.
    assert!(
        storage
            .invalidate(&key(3), 4, &mut budget)
            .unwrap()
            .removed
            .is_some()
    );
    assert_eq!(
        storage.cut_intact(tenure, counter).map(|again| again.cut()),
        Ok(proof.cut())
    );
    storage.pool().replaced();
    assert_eq!(
        storage.cut_intact(tenure, counter),
        Err(CaptureError::Replaced),
        "a replacement after the start leaves the pass unprovable though its removal was recorded"
    );
    drop(dev);
}

/// How the damaged-removal history removes the entry, and whether a fill of another key, the refill, then takes
/// the unit that the entry's slot returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Removal {
    /// An eviction removes the entry, and the refill follows.
    EvictedRefilled,
    /// A second publication of the entry's key replaces it, and the refill follows.
    ReplacedRefilled,
    /// A second publication of the entry's key replaces it, and no fill follows.
    Replaced,
    /// An INVALIDATE whose coverage page is committed removes the entry, and no fill follows. It is two acts:
    /// `Storage::invalidate`, which records the REMOVE, then the commit of the key's interval to its coverage page,
    /// which a helper makes under the tenure's session with no owner driven.
    Invalidated,
    /// The INVALIDATE's control: `Storage::invalidate` removes the entry, no coverage write of the key is committed,
    /// and no fill follows.
    InvalidatedUncovered,
}

impl Removal {
    /// Whether the refill follows the removal.
    fn refilled(self) -> bool {
        matches!(self, Self::EvictedRefilled | Self::ReplacedRefilled)
    }

    /// Whether the storage call of an INVALIDATE removes the entry.
    fn invalidates(self) -> bool {
        matches!(self, Self::Invalidated | Self::InvalidatedUncovered)
    }
}

/// What the damaged-removal history does to the medium between its two tenures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AtRest {
    /// The removal's block is damaged in the drawn sectors.
    Damaged,
    /// The medium stays as the first tenure left it: the sibling.
    Intact,
    /// The planted control: the removal's block is damaged, and the entry's unit is written again with a record of the
    /// entry's own identity that carries the refill's published bytes.
    Planted,
}

/// What one root draws of the damaged-removal history.
#[derive(Debug, Clone)]
struct RemovalDraw {
    root: u64,
    /// The objects published ahead of the entry and behind it, which are the bystanders, then the entry and the
    /// refill.
    before: Vec<u8>,
    after: Vec<u8>,
    entry: u8,
    refill: u8,
    /// The one length of every body of the run, within the fixture's body cap of 200 bytes.
    len: usize,
    /// The volume ticks, and the service drains beyond the first, between the durable removal and the refill. A
    /// drain is one call of the fill-table service, then eight rounds of one grace-certification call and one
    /// slot-service call, in that order; a call of either can return with no pass made.
    idle: u64,
    service: u64,
    /// The sectors of the removal's block that the damage changes, one bit a sector, at least one.
    sectors: u8,
    /// The certified end the harness gives the tenure's suffix in the store record, from 0 to the LSN of the
    /// removal's block. Every object published ahead of the removal takes one block of the suffix, so that LSN is
    /// their count, and at that end the removal's block is the first block at the certified end.
    certified: u64,
}

impl RemovalDraw {
    /// The draw of `root`: one to five bystanders split at a drawn place around the entry, the objects as a walk
    /// from a drawn one among the 50 whose keys the fixture's index places, a body length of 1 to 200 bytes, up to
    /// three ticks and two further service drains, a nonempty set of the block's eight sectors, and a certified
    /// end from 0 to the count of the bystanders and the entry.
    fn of(root: u64) -> Self {
        let mut rng = super::super::super::seeded::SplitMix64::new(root);
        let bystanders = 1 + rng.below(5) as usize;
        let before = rng.below(bystanders as u64 + 1) as usize;
        let first = rng.below(50);
        // A stride of 7 is coprime to 50, so the walk names distinct objects.
        let objects: Vec<u8> = (0..bystanders as u64 + 2)
            .map(|at| 1 + ((first + 7 * at) % 50) as u8)
            .collect();
        Self {
            root,
            before: objects[..before].to_vec(),
            after: objects[before..bystanders].to_vec(),
            entry: objects[bystanders],
            refill: objects[bystanders + 1],
            len: 1 + rng.below(200) as usize,
            idle: rng.below(4),
            service: rng.below(3),
            sectors: 1 + rng.below(255) as u8,
            certified: rng.below(bystanders as u64 + 2),
        }
    }

    /// The body of object `n`'s first publication: bytes that the root and the object fix.
    fn body(&self, n: u8) -> Vec<u8> {
        let seed = self.root ^ (u64::from(n) << 32);
        let mut rng = super::super::super::seeded::SplitMix64::new(seed);
        (0..self.len).map(|_| rng.next_u64() as u8).collect()
    }

    /// The body of the entry's second publication: its first body with every byte inverted, so the two differ at
    /// every byte.
    fn replacement(&self) -> Vec<u8> {
        self.body(self.entry).iter().map(|byte| !byte).collect()
    }

    /// The bystanders in publication order.
    fn bystanders(&self) -> impl Iterator<Item = u8> + '_ {
        self.before.iter().chain(&self.after).copied()
    }

    /// Step 1 publishes objects in the returned order.
    fn published(&self, removal: Removal) -> Vec<u8> {
        let entry = [self.entry];
        let mut order: Vec<u8> = (self.before.iter().chain(&entry))
            .chain(&self.after)
            .copied()
            .collect();
        if removal == Removal::EvictedRefilled && self.after.is_empty() && order.len() > 1 {
            let last = order.len() - 1;
            order.swap(last - 1, last);
        }
        order
    }

    /// What the lookups of the bystanders' keys give where every bystander serves its own published bytes.
    fn bystanders_served(&self) -> Vec<Looked> {
        self.bystanders()
            .map(|n| Ok((ReadStatus::Complete, bytes(&key(n), &self.body(n)))))
            .collect()
    }
}

/// What the successor of one damaged-removal history showed.
#[derive(Debug)]
struct RemovalSeen {
    removal: Removal,
    at_rest: AtRest,
    draw: RemovalDraw,
    /// How the warm load ended, its suffixes whose first hole is damage, its suffixes whose first hole ends the
    /// unflushed tail, the entries its conversion omitted, and the entries it installed.
    outcome: MetadataOutcome,
    damage: u32,
    tails: u32,
    omitted: u64,
    installed: u64,
    /// The LSN of the removal's block, and the certified ends the load raised, as `Volume::certified` gave them:
    /// for each suffix it raised, the pair of the suffix's session and the LSN to which the load read that suffix
    /// whole, which is its first hole, or its recorded end where it has none; `None` when the load did not end
    /// open or raised no end, as where the store record's certified end stands at that LSN.
    r: u64,
    raised: Option<Vec<(u64, u64)>>,
    /// What the lookups of the entry's key and of each bystander's gave, the bystanders in publication order;
    /// `None` and empty when the load did not end open.
    removed: Option<Looked>,
    bystanders: Vec<Looked>,
    /// `later` records lookup results for objects published after the removal; `behind` counts the blocks the warm
    /// load checked beyond a tail hole.
    later: Vec<Looked>,
    behind: u64,
}

thread_local! {
    static ROWS_LATER: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    static ROWS_LOST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static ROWS_KIND: std::cell::Cell<Option<crate::bind::DeviceKind>> =
        const { std::cell::Cell::new(None) };
    static ROWS_HEAD: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static ROWS_AHEAD: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    static ROWS_EARLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static ROWS_AHEAD_SEEN: std::cell::RefCell<Vec<Looked>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn objects_ahead(draw: &RemovalDraw) -> Vec<u8> {
    let named: Vec<u8> = draw.bystanders().chain([draw.entry, draw.refill]).collect();
    (1..=50u8)
        .rev()
        .filter(|n| !named.contains(n))
        .take(ROWS_AHEAD.get() as usize)
        .collect()
}

fn objects_behind(draw: &RemovalDraw) -> Vec<u8> {
    let named: Vec<u8> = draw.bystanders().chain([draw.entry, draw.refill]).collect();
    (1..=50u8)
        .filter(|n| !named.contains(n))
        .take(ROWS_LATER.get() as usize)
        .collect()
}

/// The damaged-removal history. Its properties are IDENTITY-BEFORE-BYTES of the `storage` module, under which a
/// read exposes payload bytes only behind a record header whose key, incarnation, session and cache version pass
/// the read predicate against the index entry, and NO-SKIP of `storage::recovery::delta_replay`, under which a
/// suffix's first hole is its unflushed tail when it lies at or above the certified end, in a block that failed
/// its identity or crc check and that no block of the suffix passing those two checks follows. The history shows
/// what the two give together once the block of a durable removal is lost at rest after the removed entry's unit
/// returned: behind an eviction or a replacement the load restores the entry, and a read of its key is a miss or the
/// entry's own published bytes. Behind an INVALIDATE whose coverage page is committed, that page is the one exclusion
/// left, and the successor fences it ahead of its load: the load omits the entry, and no read returns a byte of the
/// invalidated version.
///
/// 1. A tenure over an open suffix publishes the bystanders and the entry, then publishes one capture pass through
///    the store double, whose record names from then on that pass's checkpoint, its cut and the tenure's suffix
///    with the certified end the harness gave it, which the root draws from 0 to `r`.
/// 2. The entry is removed as `removal` says. The log's head `r` is read first, so the removal's record lands in
///    block `r`. Behind the storage call of an INVALIDATE the key's interval `[0, 0]` is committed to its coverage page
///    in the store double, and [`Removal::InvalidatedUncovered`] leaves that write out.
/// 3. The tenure ticks until the durable prefix passes `r`.
/// 4. The volume ticks the drawn times, and one service drain runs and then the drawn further ones, which returns
///    the entry's unit. A drain is one call of the fill-table service, then eight rounds of one
///    grace-certification call and one slot-service call, in that order; a call of either can return with no pass
///    made.
/// 5. A refilled removal publishes the refill. No tick follows, so the refill's INSERT stays in the log's open
///    block and no block above `r` reaches the medium.
/// 6. The tenure's device is dropped with no quiesce, the medium changes as `at_rest` says, and the standby takes
///    the volume over, loads warm, and looks up and reads the entry's key and each bystander's.
///
/// Every premise names its step and is asserted where it forms, and a panic inside the history prints the removal,
/// the medium's change and the draw of its run. The one premise read elsewhere is step 5's on the medium, which is
/// read behind the crash, from the medium the successor reads.
fn damaged_removal(removal: Removal, at_rest: AtRest, draw: &RemovalDraw) -> RemovalSeen {
    use super::super::super::boundary_tests::free_runs;
    use super::super::super::device::BlockWrite;
    use super::super::super::evict::Commit;
    use super::super::super::evict_tests::generous;
    use super::super::super::layout::SECTOR;
    use super::super::super::page_coverage::{Interval, decode_entries, page_of};
    use super::super::super::recovery::delta::{Block, Identity, verifies};
    use super::super::super::store_tests::page;
    use super::super::super::volume_fixture::{device_byte, extent, identity_bytes};
    // A panic inside the history, of a premise or of a helper, names the run it came from.
    struct Run<'a>(Removal, AtRest, &'a RemovalDraw);
    impl Drop for Run<'_> {
        fn drop(&mut self) {
            if std::thread::panicking() {
                let Self(removal, at_rest, draw) = self;
                eprintln!(
                    "the damaged-removal history panicked under {removal:?}, {at_rest:?}, {draw:?}"
                );
            }
        }
    }
    let _run = Run(removal, at_rest, draw);
    let _kind = ROWS_KIND.get().map(|kind| {
        use crate::bind::DeviceKind::{Ebs, Hdd, Nvme};
        let set: fn(&mut crate::storage::AttachFacts) = match kind {
            Hdd => |facts| facts.kind = Hdd,
            Ebs => |facts| facts.kind = Ebs,
            Nvme => |facts| facts.kind = Nvme,
        };
        super::super::super::volume_fixture::OfKind::hold(set)
    });
    assert!(
        at_rest != AtRest::Planted || removal.refilled(),
        "premise (step 6): the planted control writes its record behind a refilled removal"
    );
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let media = dev.control.shared_media();
    let session = predecessor_session().get();
    let suffix = Suffix {
        session,
        start: 0,
        certified: draw.certified,
        end: 16,
    };
    let records = shard_store_with(named(), false, 4, (0, &[suffix]));
    // Whether the unit of block `lsn` holds a block of the tenure's suffix that passes its header check and its
    // chunk checksum.
    let holds = |medium: &[u8], lsn: u64| {
        let (shard, at) = (shard(), (DELTA + lsn) as usize * IO_UNIT);
        let block = Block {
            shard,
            session,
            lsn,
        };
        let unit = &medium[at..at + IO_UNIT];
        verifies(Crc32c::detect(), BlockWrite::Atomic, block, session, unit)
    };

    // Step 1. The store double's record first names `named()`, a checkpoint that no tenure of this fixture wrote,
    // so the history publishes a pass of its own and the successor's load reads a checkpoint whose units are on
    // the medium. The capture start seals the open block, and a sealed block goes before a checkpoint-unit write,
    // so the suffix drains before the pass is published.
    let (entry, body) = (key(draw.entry), draw.body(draw.entry));
    let mut id = None;
    for n in &draw.published(removal) {
        let lease = publish(&storage, &mut dev, &key(*n), &draw.body(*n))
            .expect("premise (step 1): the bystanders and the entry publish");
        id = id.or((*n == draw.entry).then(|| lease.id()));
    }
    let id = id.expect("the entry is among the published objects");
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    let mut host = client(&records);
    let read = host
        .read::<ShardRecord>(super::super::super::store::Key::Shard(shard()))
        .unwrap();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
    let pass = entry_cap::publish_pass(
        &storage,
        &mut dev,
        (&mut host, &mut possible),
        (&read, Own::of(read.value()), Some(named())),
        (session, counter),
    );
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let identity = Identity {
        key: entry,
        allocation: id.record_tag(),
        session,
        version: 0,
    };
    let locator = storage.live_pool().unwrap().records()[id.slot_index()].locator();
    assert!(
        extent(&storage, &dev.control, locator)
            == identity_bytes(&storage, &identity, &entry[..4], &body),
        "premise (step 1): the medium holds at the entry's extent the record of the entry's identity with its \
         published bytes"
    );
    let ahead = objects_ahead(draw);
    for n in &ahead {
        let lease = publish(&storage, &mut dev, &key(*n), &draw.body(*n))
            .expect("premise (ahead): each object between the cut and the removal publishes");
        drop(lease);
        settle(&storage, &mut dev.volume, &dev.control);
    }

    // Step 2.
    let (_, r, idle) = log(&storage);
    assert!(
        idle,
        "premise (step 2): the log is idle ahead of the removal, so the removal's record lands in block r"
    );
    assert_eq!(
        r,
        draw.bystanders().count() as u64 + 1 + ahead.len() as u64,
        "premise (step 2): each object published ahead of the removal took one block of the suffix, so the \
         certified ends a root draws reach r"
    );
    // The key's coverage page as the store double holds it: its fence, whether it is saturated and its entries.
    let covered = || {
        let pages = restart_tests::shard_now(&records).pages;
        let held = page(&records, page_of(&entry, pages));
        (held.fence, held.saturated, decode_entries(&held.entries))
    };
    let zero = Interval::new(CacheVersion(0), CacheVersion(0)).unwrap();
    let committed = match removal {
        Removal::Invalidated => vec![(entry, zero)],
        _ => Vec::new(),
    };
    match removal {
        Removal::EvictedRefilled => {
            // Leases keep the bystanders resident, so the hand's victim is the entry.
            let mut reader = storage.register().unwrap();
            let held: Vec<_> = (draw.bystanders())
                .map(|n| lookup(&mut reader, &key(n), 4).unwrap())
                .collect();
            let victim = (0..64).find_map(|_| {
                let step = storage.evict_step(&mut generous(), |_, _| true).unwrap();
                match step.commit {
                    Some(Commit::Evicted { victim, .. }) => Some(victim),
                    _ => None,
                }
            });
            assert_eq!(
                victim,
                Some(id),
                "premise (step 2): the eviction takes the entry"
            );
            drop(held);
        }
        Removal::ReplacedRefilled | Removal::Replaced => {
            let replaced = publish(&storage, &mut dev, &entry, &draw.replacement());
            drop(replaced.expect("premise (step 2): the entry's second publication publishes"));
        }
        Removal::Invalidated | Removal::InvalidatedUncovered => {
            let ended = storage.invalidate(&entry, 4, &mut WorkBudget::new(1 << 20));
            assert_eq!(
                ended.unwrap().removed.map(|(gone, _)| gone),
                Some(id),
                "premise (step 2): the storage call of the INVALIDATE takes the entry"
            );
            if removal == Removal::Invalidated {
                acknowledged_invalidation(&records, entry);
            }
            assert_eq!(
                covered(),
                (
                    if committed.is_empty() { 0 } else { session },
                    false,
                    Some(committed.clone())
                ),
                "premise (step 2): the key's coverage page holds the interval [0, 0] of the key alone under the \
                 tenure's fence, and where no coverage write is committed it is the empty page of the store's start"
            );
        }
    }

    // Step 3.
    settle(&storage, &mut dev.volume, &dev.control);
    let prefix = (dev.volume.journal_words.prefix).load(std::sync::atomic::Ordering::Acquire);
    let evicted = removal == Removal::EvictedRefilled;
    let recorded = holds(&media.borrow(), r)
        && match &block_records(&dev.control, r)[..] {
            held if removal.invalidates() => {
                let cause = Cause::Invalidate;
                held == [Record::Remove { identity, cause }]
            }
            [Record::Remove { identity: gone, .. }] => evicted && *gone == identity,
            [Record::Replace { old, .. }] => !evicted && *old == identity,
            _ => false,
        };
    assert!(
        prefix > r && recorded,
        "premise (step 3): the durable prefix is past r and block r on the medium holds the removal's record \
         alone, the entry's REMOVE, with the cause Invalidate behind an INVALIDATE, or its REPLACE: prefix \
         {prefix}, r {r}"
    );
    let stored = restart_tests::shard_now(&records);
    assert!(
        (stored.checkpoint, stored.cut) == (pass.value().checkpoint, pass.value().cut)
            && stored.ancestry.as_slice() == [suffix]
            && (stored.checkpoint).is_some_and(|named| named.capture == counter)
            && (suffix.certified <= r && stored.cut + ahead.len() as u64 == r),
        "premise (step 3): the store record names the checkpoint of the tenure's pass and the tenure's suffix, \
         whose certified end, as the harness gave it, lies at or below r and whose cut is r, so block r is the \
         first block a replay reads: r {r}, {stored:?}"
    );
    assert!(log(&storage).2, "premise (step 3): the log is idle");
    let later = objects_behind(draw);
    if ROWS_EARLY.get() {
        for n in &later {
            let lease = publish(&storage, &mut dev, &key(*n), &draw.body(*n))
                .expect("premise (early): each object behind the removal publishes");
            drop(lease);
            settle(&storage, &mut dev.volume, &dev.control);
        }
    }

    // Step 4. No slot service ran behind the removal, and a volume tick runs none, so behind the drawn ticks the
    // entry's units are still held: the drains are the first slot service behind the removal.
    let (first, units) = (locator.start_unit(), u64::from(locator.len_units()));
    let returned = || {
        (free_runs(&storage).into_iter())
            .any(|(start, len)| start <= first && first + units <= start + len)
    };
    for _ in 0..draw.idle {
        tick(&mut dev.volume, &dev.control);
    }
    assert!(
        !returned(),
        "premise (step 4): the entry's units are held until slot service runs"
    );
    for _ in 0..=draw.service {
        serve(&storage);
    }
    assert!(
        returned(),
        "premise (step 4): slot service returned the entry's units"
    );

    // Step 5. The fill's payload write ends before its publication appends the INSERT, and nothing ticks the
    // volume behind the publication, so the INSERT stays in the log's open block.
    let refill = key(draw.refill);
    if removal.refilled() {
        let next = storage.pool().capture_lock().unwrap().suffix.next_seq();
        let refilled = publish(&storage, &mut dev, &refill, &draw.body(draw.refill))
            .expect("premise (step 5): the refill publishes");
        let theirs = Identity {
            key: refill,
            allocation: refilled.id().record_tag(),
            ..identity
        };
        drop(refilled);
        assert!(
            extent(&storage, &dev.control, locator)
                == identity_bytes(&storage, &theirs, &refill[..4], &draw.body(draw.refill))
                && theirs.allocation != identity.allocation,
            "premise (step 5): the entry's unit holds the refill's record, whose header names the refill's key \
             and an allocation word other than the entry's"
        );
        let (appended, head, idle, queued) = {
            let pool = storage.pool();
            let capture = pool.capture_lock().unwrap();
            let log = &capture.suffix;
            (log.next_seq() - next, log.head(), log.idle(), log.queued())
        };
        assert!(
            appended == 1 && !idle && head == r + 1 && queued.0 == 1 && queued.1 > 0,
            "premise (step 5): the refill's publication appended one record to the log, which holds it in its \
             open block at the head r + 1 with no block sealed behind r: appended {appended}, idle {idle}, \
             head {head}, r {r}, blocks and open bytes {queued:?}"
        );
    }

    if !later.is_empty() && !ROWS_EARLY.get() {
        settle(&storage, &mut dev.volume, &dev.control);
        for n in &later {
            let lease = publish(&storage, &mut dev, &key(*n), &draw.body(*n))
                .expect("premise (later): each object behind the removal publishes");
            drop(lease);
            settle(&storage, &mut dev.volume, &dev.control);
        }
    }
    let changed = r - ahead.len() as u64;
    if !later.is_empty() || !ahead.is_empty() {
        let (_, head, idle) = log(&storage);
        let prefix = (dev.volume.journal_words.prefix).load(std::sync::atomic::Ordering::Acquire);
        let whole = (changed..prefix).all(|lsn| holds(&media.borrow(), lsn));
        let behind = (later.len() + ahead.len()) as u64;
        assert!(
            (idle || removal.refilled()) && prefix >= changed + behind && head >= prefix && whole,
            "premise (later): the durable prefix covers the changed block and each block behind it, and \
             every block from the changed one to the prefix passes its checks on the medium: prefix \
             {prefix}, head {head}, changed {changed}, r {r}"
        );
        ROWS_HEAD.set(prefix);
    }

    // Step 6. The crash, then the medium at rest.
    assert!(
        dev.control.held().is_empty(),
        "premise (step 6): the device holds no command of the tenure at the crash"
    );
    let at = device_byte(&storage, locator);
    drop(dev);
    {
        let mut medium = media.borrow_mut();
        // Step 5's premise on the medium, read once the device is gone. Fresh media are zero, so a unit of the
        // suffix above r that holds another byte was written.
        let above = (DELTA + r + 1) as usize * IO_UNIT..(DELTA + suffix.end) as usize * IO_UNIT;
        assert!(
            !later.is_empty() || medium[above].iter().all(|byte| *byte == 0),
            "premise (step 5): no block above r is on the medium: r {r}"
        );
        if at_rest != AtRest::Intact {
            let block = (DELTA + changed) as usize * IO_UNIT;
            if ROWS_LOST.get() {
                medium[block..block + IO_UNIT].fill(0);
            }
            let drawn = (0..IO_UNIT / SECTOR).filter(|sector| draw.sectors >> sector & 1 == 1);
            for sector in drawn.filter(|_| !ROWS_LOST.get()) {
                let damaged = &mut medium[block + sector * SECTOR..][..SECTOR];
                damaged.iter_mut().for_each(|byte| *byte = !*byte);
            }
            // A block that failed its content alone would count as passed and make the hole damage.
            assert!(
                !holds(&medium, changed),
                "premise (step 6): the damaged block r fails its header check or its chunk checksum"
            );
        }
        if at_rest == AtRest::Planted {
            let planted =
                identity_bytes(&storage, &identity, &refill[..4], &draw.body(draw.refill));
            medium[at..at + planted.len()].copy_from_slice(&planted);
        }
    }
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    takeover(
        &records,
        &media,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            if removal.invalidates() {
                let (fence, saturated, held) = covered();
                assert!(
                    fence > session && !saturated && held.as_ref() == Some(&committed),
                    "premise (step 6): ahead of the load the successor fenced the key's coverage page and kept what \
                     step 2 left on it: fence {fence}, saturated {saturated}, {held:?}"
                );
            }
            load(volume, control);
            let warm = volume.recovery_report().warm;
            let mut seen = RemovalSeen {
                removal,
                at_rest,
                draw: draw.clone(),
                outcome: volume.metadata_outcome(),
                damage: warm.suffix_damage,
                tails: warm.suffix_tails,
                omitted: warm.omitted,
                installed: warm.installed,
                r,
                raised: None,
                removed: None,
                bystanders: Vec::new(),
                later: Vec::new(),
                behind: warm.suffix_behind,
            };
            if seen.outcome != MetadataOutcome::Open {
                return seen;
            }
            live(storage, volume);
            let ends = (volume.certified()).map(|ends| ends.as_slice().to_vec());
            seen.raised = ends.filter(|ends| !ends.is_empty());
            let mut reader = storage.register().unwrap();
            let mut looked = |n: u8| {
                lookup(&mut reader, &key(n), 4).map(|lease| {
                    let delivered = read_back(volume, control, &lease);
                    (delivered.status, delivered.bytes)
                })
            };
            seen.removed = Some(looked(draw.entry));
            seen.bystanders = draw.bystanders().map(&mut looked).collect();
            seen.later = objects_behind(draw).into_iter().map(&mut looked).collect();
            let ahead: Vec<Looked> = objects_ahead(draw).into_iter().map(&mut looked).collect();
            ROWS_AHEAD_SEEN.with(|seen| *seen.borrow_mut() = ahead);
            seen
        },
    )
}

/// Judges one damaged-removal history from what its successor showed: the load, then the read of the entry's key,
/// whose byte assertion stands ahead of the exact reading of each case, then the bystanders, the count of omitted
/// entries behind an INVALIDATE and the count of installed ones.
fn judge_removal(seen: &RemovalSeen) {
    use AtRest::{Damaged, Intact, Planted};
    use Removal::{EvictedRefilled, Invalidated, InvalidatedUncovered, Replaced, ReplacedRefilled};
    let draw = &seen.draw;
    let intact = seen.at_rest == Intact;
    // The load read the suffix whole to its first hole and raises the certified end to it, for the tenure's suffix
    // and for no other. Where the drawn certified end is r itself, a hole at r raises none, and any other first
    // hole of a replay from r lies above r and raises one.
    let end = seen.r + u64::from(intact);
    let raised = (end > draw.certified).then(|| vec![(predecessor_session().get(), end)]);
    assert_eq!(
        (seen.outcome, seen.damage, seen.tails, &seen.raised),
        (MetadataOutcome::Open, 0, 1, &raised),
        "the load ends open and reports no suffix damage and one tail, which behind the damage is block r, the \
         first hole of the suffix, and behind the intact block the block after it, and it raises the certified \
         end to that hole, for the tenure's suffix alone, unless the store record's stands there: {seen:?}"
    );
    let entry = key(draw.entry);
    let own = bytes(&entry, &draw.body(draw.entry));
    // The byte assertion, behind the damage: whatever the read delivered is a prefix of the entry's own published
    // bytes, and a miss or a refused read delivered nothing. Behind the intact block a replaced key serves its
    // second publication, which the exact reading below holds.
    let delivered = match &seen.removed {
        Some(Ok((_, delivered))) => &delivered[..],
        _ => &[],
    };
    // An invalidated version's own bytes are the ones a read may not return, so an INVALIDATE has an assertion of its
    // own ahead of the one that accepts them.
    assert!(
        !seen.removal.invalidates() || delivered.is_empty(),
        "no read behind the load returns a byte of the invalidated version: {seen:?}"
    );
    assert!(
        intact || own.starts_with(delivered),
        "a read of the removed key is a miss or the entry's own published bytes: {seen:?}"
    );
    let complete = |bytes: Vec<u8>| Some(Ok((ReadStatus::Complete, bytes)));
    let refused = Some(Ok((
        ReadStatus::HeaderMismatch(HeaderMismatch::Key),
        Vec::new(),
    )));
    let (removed, beside) = match (seen.at_rest, seen.removal) {
        // The intact block's tombstone excludes the entry: an evicted key misses, and a replaced key serves its
        // second publication.
        (Intact, EvictedRefilled) => (Some(Err(LookupError::Missing)), 0),
        (Intact, ReplacedRefilled | Replaced) => (complete(bytes(&entry, &draw.replacement())), 1),
        // The tombstone went with the damaged block, so the load restores the entry. Where nothing took its unit
        // the entry reads its own record, and where the refill took it the read's header check refuses the key.
        (Damaged | Planted, Replaced) => (complete(own), 1),
        (Damaged | Planted, EvictedRefilled | ReplacedRefilled) => (refused, 1),
        // The intact block's tombstone excludes an invalidated entry too, and behind the damage the successor's fenced
        // coverage does. The damaged run of `InvalidatedUncovered` has neither exclusion and fails the INVALIDATE's
        // assertion above.
        (_, Invalidated | InvalidatedUncovered) => (Some(Err(LookupError::Missing)), 0),
    };
    assert_eq!(
        seen.removed, removed,
        "behind the damage the lookup of an evicted or a replaced key finds the restored entry, whose read ends \
         in the header's key refusal with no byte over the refill and completes with the entry's own bytes \
         where nothing took its unit; behind the intact block an evicted key misses and a replaced key serves \
         its second publication; an invalidated key misses behind either: {seen:?}"
    );
    let bystanders = draw.bystanders_served();
    assert_eq!(
        seen.bystanders, bystanders,
        "every bystander serves its own published bytes: {seen:?}"
    );
    // The replay's REMOVE takes an entry out ahead of the load's conversion, which then has nothing to omit.
    assert!(
        !seen.removal.invalidates() || seen.omitted == u64::from(!intact),
        "behind an INVALIDATE the load omits the one entry where its block is damaged and none where the block is \
         whole: {seen:?}"
    );
    // The count states what this load keeps. It passes no judgment on whether a recovery should keep a restored
    // entry.
    assert_eq!(
        seen.installed,
        bystanders.len() as u64 + beside,
        "the load installs every bystander and {beside} further: behind the damage the one evicted or replaced \
         entry whose tombstone the damaged block held, with a replacement's new entry lost in that block, and \
         behind the intact block a replaced key's second publication and nothing of an evicted key; nothing of \
         an invalidated key behind either: {seen:?}"
    );
}

/// The removals of the damaged-removal history that [`removals_hold`] runs: the eviction and the replacements.
const REMOVALS: [Removal; 3] = [
    Removal::EvictedRefilled,
    Removal::ReplacedRefilled,
    Removal::Replaced,
];

/// The number of roots the damaged-removal history and its sibling run under: roots 0 to 499.
const REMOVAL_SWEEP_ROOTS: u64 = 500;

/// The roots the seeded test pins. Root 33538 draws the entry published first with a one-byte body, no tick and no
/// further service drain, and damage in sectors behind the block's header. Root 7897 draws the entry published last
/// with a 196-byte body and damage in the header's sector alone. Root 3857 draws the entry between five
/// bystanders, three ticks, two further service drains and damage in all eight sectors. The first two draw the
/// certified end 1, below their removal's blocks 2 and 3, and root 3857 draws 6, the LSN of its removal's block.
const REMOVAL_ROOTS: [u64; 3] = [33538, 7897, 3857];

/// Runs the damaged-removal history under each of `roots` with the medium changed as `at_rest` says, each removal
/// in turn, and judges every run. A judgment that fails prints its assertion, and the first root with a failed
/// judgment fails the test behind its last removal, so one run names every removal that failed for that root. A
/// premise that fails to form panics inside the history by its name.
fn removals_hold(at_rest: AtRest, roots: impl IntoIterator<Item = u64>) {
    for root in roots {
        let draw = RemovalDraw::of(root);
        let mut failed = Vec::new();
        for removal in REMOVALS {
            let seen = damaged_removal(removal, at_rest, &draw);
            if std::panic::catch_unwind(|| judge_removal(&seen)).is_err() {
                failed.push(removal);
            }
        }
        assert!(
            failed.is_empty(),
            "root {root}, {at_rest:?}: the judgment failed under {failed:?}, each with its assertion above"
        );
    }
}

/// A removal's durable block, at or above the certified end, is damaged at rest after the removed entry's slot
/// returned: the entry is evicted or replaced, its record's block persists, slot service returns its unit, a fill
/// of another key takes the unit in two of the three removals, the tenure is lost, and the block then fails its
/// header check or its chunk checksum. The root draws the store record's certified end from 0 to the block's LSN,
/// so the block lies above the certified blocks in every run and is the first block at the certified end in some.
/// Under each of 500 roots the successor's load ends open and takes the block for the unflushed tail with no
/// suffix damage, so the tombstone is lost and the load restores the evicted or replaced entry. A read of its key
/// delivers nothing that is not the entry's own published bytes: over the refill's record it ends in the header's
/// key refusal with no byte, and where nothing took the unit it completes with the entry's bytes. Every bystander
/// serves its own bytes. The load installs the bystanders and that one restored entry, and a replacement's new
/// entry is lost with the damaged block.
#[test]
fn a_durable_remove_block_damaged_above_the_certified_end_after_its_slot_returned_is_read_as_the_tail_and_no_hit_serves_another_identitys_bytes()
 {
    removals_hold(AtRest::Damaged, 0..REMOVAL_SWEEP_ROOTS);
}

/// The sibling: the same steps under the same roots with the removal's block left as the tenure wrote it. The load
/// applies the block, so the removed entry stays excluded: an evicted key misses, and a replaced key serves its
/// second publication.
#[test]
fn a_durable_remove_block_left_whole_after_its_slot_returned_keeps_its_entry_excluded() {
    removals_hold(AtRest::Intact, 0..REMOVAL_SWEEP_ROOTS);
}

/// The seeded test: the history and its sibling under the three pinned roots, whose draws it holds to the shapes
/// they were pinned for.
#[test]
fn the_damaged_remove_block_history_and_its_sibling_hold_under_their_pinned_roots() {
    let shapes = REMOVAL_ROOTS.map(|root| {
        let draw = RemovalDraw::of(root);
        let around = (draw.before.len(), draw.after.len());
        (
            around,
            draw.len,
            (draw.idle, draw.service),
            draw.sectors,
            draw.certified,
        )
    });
    assert_eq!(
        shapes,
        [
            ((0, 1), 1, (0, 0), 0b0010_1110, 1),
            ((2, 0), 196, (1, 2), 1, 1),
            ((1, 4), 172, (3, 2), 0xff, 6)
        ],
        "premise: the pinned roots draw the bystanders ahead of the entry and behind it, the body length, the \
         ticks and further service drains, the damaged sectors and the certified end they were pinned for"
    );
    removals_hold(AtRest::Damaged, REMOVAL_ROOTS);
    removals_hold(AtRest::Intact, REMOVAL_ROOTS);
}

/// Runs the damaged-removal history of [`Removal::Invalidated`] under each of `roots` with the medium changed as
/// `at_rest` says, and judges every run. The first run that fails ends the test, and its panic prints the run's root.
/// No fill takes the entry's unit, so the slot's return and the drawn ticks and service drains are premises of the
/// history and change nothing that the successor reads.
fn invalidations_hold(at_rest: AtRest, roots: impl IntoIterator<Item = u64>) {
    for root in roots {
        judge_removal(&damaged_removal(
            Removal::Invalidated,
            at_rest,
            &RemovalDraw::of(root),
        ));
    }
}

/// The durable REMOVE block of an INVALIDATE whose coverage page is committed, at or above the certified end, is
/// damaged at rest after the invalidated entry's slot returned. Under each of 500 roots the successor's load ends open
/// and takes the block for the unflushed tail with no suffix damage, so the replay excludes nothing, and the committed
/// page, which the successor fenced, makes the load omit the entry. The key misses, so no read behind the load returns
/// a byte of the invalidated version, and the load installs the bystanders alone, each of which serves its own bytes.
#[test]
fn a_durable_invalidate_block_damaged_above_the_certified_end_is_read_as_the_tail_and_no_read_returns_the_invalidated_version()
 {
    invalidations_hold(AtRest::Damaged, 0..REMOVAL_SWEEP_ROOTS);
}

/// The sibling: the same steps under the same roots with the INVALIDATE's block left as the tenure wrote it. The
/// replay applies the block's REMOVE and takes the entry out ahead of the load's conversion, so the key misses and the
/// load omits nothing.
#[test]
fn a_durable_invalidate_block_left_whole_excludes_its_entry_ahead_of_the_loads_conversion() {
    invalidations_hold(AtRest::Intact, 0..REMOVAL_SWEEP_ROOTS);
}

/// The INVALIDATE's history and its sibling under the three pinned roots, whose shapes the seeded test of the
/// eviction and the replacements holds.
#[test]
fn the_damaged_invalidate_block_history_and_its_sibling_hold_under_the_pinned_roots() {
    invalidations_hold(AtRest::Damaged, REMOVAL_ROOTS);
    invalidations_hold(AtRest::Intact, REMOVAL_ROOTS);
}

/// Planted defect: behind the damage the entry's unit holds a record of the entry's own identity that carries the
/// refill's published bytes, which is what a read would deliver if its identity check admitted the refill's
/// record. The history's premises and the load's judgment pass, the read's header check admits the planted record
/// and the read completes with the refill's bytes, and the byte assertion rejects that read.
#[test]
#[should_panic(expected = "a read of the removed key is a miss or the entry's own published bytes")]
fn negative_control_a_record_of_the_removed_identity_that_carries_the_refills_bytes_fails_the_byte_assertion()
 {
    let draw = RemovalDraw::of(REMOVAL_ROOTS[2]);
    let seen = damaged_removal(Removal::EvictedRefilled, AtRest::Planted, &draw);
    let refills = bytes(&key(draw.refill), &draw.body(draw.refill));
    assert_eq!(
        seen.removed,
        Some(Ok((ReadStatus::Complete, refills))),
        "premise: the read of the planted record completes with the refill's published bytes: {seen:?}"
    );
    judge_removal(&seen);
}

/// The control of the INVALIDATE's history: the same steps and the same damage with no coverage write of the key
/// committed, so neither exclusion stands. The load ends open, omits nothing and restores the entry, whose read
/// completes with the invalidated version's bytes, and the judgment refuses that read.
#[test]
#[should_panic(expected = "no read behind the load returns a byte of the invalidated version")]
fn negative_control_an_invalidation_with_no_committed_coverage_write_serves_the_invalidated_version()
 {
    let draw = RemovalDraw::of(REMOVAL_ROOTS[2]);
    let seen = damaged_removal(Removal::InvalidatedUncovered, AtRest::Damaged, &draw);
    let invalidated = bytes(&key(draw.entry), &draw.body(draw.entry));
    let bystanders = draw.bystanders_served();
    assert_eq!(
        (seen.outcome, seen.omitted, seen.installed),
        (MetadataOutcome::Open, 0, bystanders.len() as u64 + 1),
        "premise: the load ends open, omits no entry and installs one entry beyond the bystanders: {seen:?}"
    );
    assert_eq!(
        (&seen.removed, &seen.bystanders),
        (&Some(Ok((ReadStatus::Complete, invalidated))), &bystanders),
        "premise: the read of the entry's key completes with the invalidated version's published bytes, and every \
         bystander serves its own: {seen:?}"
    );
    judge_removal(&seen);
}

/// The INVALIDATE's judgment holds the count of omitted entries to its arm, and that count is what tells the two
/// exclusions apart: behind the damage the successor's fenced coverage omits the entry at the load's conversion, and
/// with the block whole the replay's REMOVE takes it out ahead of the conversion, which then omits nothing. The key
/// misses and the load installs the bystanders alone behind either. Under one pinned root the damaged run and the run
/// with the block whole each pass the judgment, and each with the other's count in the place of its own fails it by
/// the count's assertion.
#[test]
fn the_judgment_of_the_damaged_invalidate_block_history_rejects_the_omitted_count_of_the_other_arm()
{
    let draw = RemovalDraw::of(REMOVAL_ROOTS[2]);
    for at_rest in [AtRest::Damaged, AtRest::Intact] {
        let mut seen = damaged_removal(Removal::Invalidated, at_rest, &draw);
        judge_removal(&seen);
        seen.omitted = 1 - seen.omitted;
        let rejected = std::panic::catch_unwind(|| judge_removal(&seen))
            .err()
            .and_then(|panic| panic.downcast::<String>().ok())
            .is_some_and(|words| {
                words.contains("behind an INVALIDATE the load omits the one entry")
            });
        assert!(
            rejected,
            "the judgment rejects the other arm's count of omitted entries by the count's assertion: {seen:?}"
        );
    }
}

/// The load's judgment holds the certified ends the load raised as the whole list. Under the pinned root whose
/// drawn certified end is the LSN of the removal's block, the damaged run raises no end and the intact run raises
/// the one pair of the tenure's session and the block behind the removal's, and each passes the judgment. The
/// damaged run with one raised pair of another session, and with two pairs, fails the judgment by the load's
/// assertion each time. So does the intact run with a pair of another session in the place of its own, which
/// differs from the expected list in the session alone, and with its own pair beside a second pair, which differs
/// in the further pair alone.
#[test]
fn the_load_judgment_of_the_damaged_remove_block_history_rejects_a_raised_end_of_another_session_and_a_second_raised_end()
 {
    let draw = RemovalDraw::of(REMOVAL_ROOTS[2]);
    let session = predecessor_session().get();
    let other = session + 1;
    let rejected = |seen: &RemovalSeen| {
        std::panic::catch_unwind(|| judge_removal(seen))
            .err()
            .and_then(|panic| panic.downcast::<String>().ok())
            .is_some_and(|words| words.contains("the load ends open and reports no suffix damage"))
    };
    let mut seen = damaged_removal(Removal::EvictedRefilled, AtRest::Damaged, &draw);
    assert_eq!(
        (draw.certified, &seen.raised),
        (seen.r, &None),
        "premise: the root draws the certified end at the removal's block and the load raised no end: {seen:?}"
    );
    judge_removal(&seen);
    for raised in [
        vec![(other, seen.r)],
        vec![(session, seen.r + 1), (other, seen.r + 1)],
    ] {
        seen.raised = Some(raised);
        assert!(
            rejected(&seen),
            "the load's judgment rejects the raised ends by its own assertion: {seen:?}"
        );
    }
    let mut whole = damaged_removal(Removal::EvictedRefilled, AtRest::Intact, &draw);
    let own = (session, whole.r + 1);
    assert_eq!(
        whole.raised,
        Some(vec![own]),
        "premise: the intact run's load raised the one pair of the tenure's session and the block behind the \
         removal's: {whole:?}"
    );
    judge_removal(&whole);
    for raised in [vec![(other, own.1)], vec![own, (other, own.1)]] {
        whole.raised = Some(raised);
        assert!(
            rejected(&whole),
            "the load's judgment rejects, by its own assertion, a list that differs from the raised pair in \
             the session alone or in a further pair alone: {whole:?}"
        );
    }
}

/// A checkpoint of the predecessor's session at slot 0 below every pass counter, which the store step tests'
/// records name.
fn named() -> NamedCheckpoint {
    NamedCheckpoint {
        slot: 0,
        session: predecessor_session().get(),
        capture: 0,
        units: 1,
    }
}

/// The store of the predecessor's record naming [`named`] at cut 0, and the set that knows it.
fn named_store() -> (Shared, PossiblyNamed) {
    let shard = ShardRecord {
        checkpoint: Some(named()),
        ..restart_tests::shard_record(4)
    };
    let possible = PossiblyNamed::new(
        (
            super::super::super::store_tests::shard(),
            predecessor_session().get(),
        ),
        layout(),
        Some(named()),
    );
    (
        restart_tests::store(shard, restart_tests::volume_record()),
        possible,
    )
}

/// The successor's log opens only over the suffix the store committed; a record naming no checkpoint, which
/// restart and takeover refuse beside a suffix, gets no reservation and leaves the log closed; an outage of the
/// reservation's write leaves the log closed, and a later call opens it.
#[test]
fn open_suffix_opens_the_log_only_over_a_committed_reservation() {
    let storage = atomic(storage(1));
    let session = predecessor_session().get();
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 4,
        margin: 1,
    };
    let bare = restart_tests::store(
        restart_tests::shard_record(4),
        restart_tests::volume_record(),
    );
    let mut host = client(&bare);
    let record = super::super::super::store::Key::Shard(shard());
    let read = host.read::<ShardRecord>(record).unwrap();
    let version = read.version();
    let own = Own::of(read.value());
    let mut possible = PossiblyNamed::new((shard(), session), layout(), None);
    let (read, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        (&storage, &[]),
        bounds,
    )
    .0
    .unwrap();
    assert!(!opened, "a record naming no checkpoint opens no suffix");
    assert_eq!(read.version(), version, "and records none");
    assert_eq!(host.read::<ShardRecord>(record).unwrap().version(), version);
    let (records, mut possible) = named_store();
    let mut host = client(&records);
    let read = host.read::<ShardRecord>(record).unwrap();
    records.schedule(Arm::Unavailable);
    assert!(
        open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (read, own),
            (&storage, &[]),
            bounds
        )
        .0
        .is_err()
    );
    assert_eq!(storage.with_suffix(|log| log.is_open()), Ok(false));
    // Capture mutex contention at the placement preserves the shard record's version and ancestry. After the mutex
    // release, `open_suffix` opens the log over the suffix the store committed.
    let read = host
        .read::<ShardRecord>(super::super::super::store::Key::Shard(shard()))
        .unwrap();
    let unreserved = (read.version(), read.value().ancestry.as_slice().to_vec());
    let held = storage.pool().capture_lock().unwrap();
    let (read, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        (&storage, &[]),
        bounds,
    )
    .0
    .unwrap();
    drop(held);
    assert!(!opened, "a busy mutex leaves the log closed");
    assert_eq!(
        (read.version(), read.value().ancestry.as_slice().to_vec()),
        unreserved,
        "a busy mutex at the placement reserves nothing"
    );
    assert_eq!(unreserved.1, [], "premise: the record holds no suffix");
    let (read, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        (&storage, &[]),
        bounds,
    )
    .0
    .unwrap();
    assert!(opened);
    assert_eq!(
        read.value().ancestry.as_slice(),
        [Suffix {
            session,
            start: 0,
            certified: 0,
            end: 4
        }]
    );
    let reserved = (read.version(), read.value().ancestry.as_slice().to_vec());
    let (read, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        (&storage, &[]),
        bounds,
    )
    .0
    .unwrap();
    assert!(!opened, "the log opens once");
    assert_eq!(
        (read.version(), read.value().ancestry.as_slice().to_vec()),
        reserved,
        "the retry reserved nothing more"
    );
}

/// While the open block waits its flush interval the tick is not ready and the writer takes
/// no capture-mutex try on any call; once the interval passes the tick wakes with no other work, seals and writes
/// the block with one try per stage, and an idle log leaves the tick idle.
#[test]
fn an_open_block_wakes_the_tick_once_its_flush_interval_passes_and_no_earlier_call_tries_the_mutex()
{
    let _kind = of_nvme();
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let limits = SuffixLimits {
        flush_ns: 10,
        ..SUFFIX_LIMITS
    };
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end: 16,
    };
    let mut log = super::super::super::recovery::suffix::SuffixLog::default();
    assert!(log.open((Crc32c::detect(), shard()), (limits, &layout()), own, 0));
    storage.with_suffix(|current| *current = log).unwrap();
    storage.platform.ticks(&[Some(1)]);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    let tries = || super::super::checkpoint::DELTA_TRIES.with(std::cell::Cell::get);
    let before = tries();
    for _ in 0..8 {
        assert!(
            !dev.volume.metadata_ready(),
            "the open block's flush time has not passed"
        );
        tick(&mut dev.volume, &dev.control);
        dev.volume.stage_delta();
    }
    assert_eq!(
        tries(),
        before,
        "no call tried the capture mutex before the flush time"
    );
    assert!(
        delta_units(&dev.control).is_empty(),
        "the interval has not passed"
    );
    storage.platform.ticks(&[Some(20)]);
    assert!(dev.volume.metadata_ready(), "the flush time wakes the tick");
    settle(&storage, &mut dev.volume, &dev.control);
    assert!(
        tries() - before <= 3,
        "seal and stage, then the result: {}",
        tries() - before
    );
    assert_eq!(delta_units(&dev.control), [DELTA]);
    assert!(
        !dev.volume.metadata_ready(),
        "an idle log leaves the tick idle"
    );
    // With every maintenance buffer taken, a sealed block waits one flush interval between tries.
    let mut taken = Vec::new();
    while let Ok(buffer) = buffers.acquire(super::super::super::device::PoolKind::Maintenance) {
        taken.push(buffer);
    }
    drop(publish(&storage, &mut dev, &key(2), &[2; 40]).unwrap());
    storage.platform.ticks(&[Some(40)]);
    let before = tries();
    for _ in 0..8 {
        tick(&mut dev.volume, &dev.control);
        dev.volume.stage_delta();
    }
    assert_eq!(
        tries() - before,
        1,
        "one try, then the block waits the flush interval"
    );
    drop(taken);
    storage.platform.ticks(&[Some(60)]);
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(delta_units(&dev.control), [DELTA, DELTA + 1]);
}

/// The sample of the tick's wake test serves the writer's own test behind it, and a further call of the writer takes one of its own.
#[test]
fn a_tick_that_finds_an_open_block_waiting_samples_the_clock_once_for_its_wake_and_its_writer() {
    let _kind = of_nvme();
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let limits = SuffixLimits {
        flush_ns: 10,
        ..SUFFIX_LIMITS
    };
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end: 16,
    };
    let mut log = super::super::super::recovery::suffix::SuffixLog::default();
    assert!(log.open((Crc32c::detect(), shard()), (limits, &layout()), own, 0));
    storage.with_suffix(|current| *current = log).unwrap();
    storage.platform.ticks(&[Some(1)]);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    let samples = || storage.platform.samples_taken();
    let before = samples();
    assert!(!dev.volume.metadata_ready(), "premise: the block waits");
    dev.volume.stage_delta();
    assert_eq!(samples() - before, 1, "the wake test and the writer");
    dev.volume.stage_delta();
    assert_eq!(samples() - before, 2, "the writer alone");
    storage.platform.ticks(&[Some(20)]);
    assert!(dev.volume.metadata_ready(), "premise: the block is due");
    let woken = samples();
    dev.volume.stage_delta();
    assert_eq!(
        samples(),
        woken,
        "the block leaves on the sample that woke it"
    );
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(delta_units(&dev.control), [DELTA]);
}

fn open_flushing(storage: &Storage<TestPlatform>) {
    let limits = SuffixLimits {
        flush_ns: 10,
        ..SUFFIX_LIMITS
    };
    open_under(storage, limits);
}

fn open_under(storage: &Storage<TestPlatform>, limits: SuffixLimits) {
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end: 16,
    };
    let mut log = SuffixLog::default();
    assert!(log.open((Crc32c::detect(), shard()), (limits, &layout()), own, 0));
    storage.with_suffix(|current| *current = log).unwrap();
}

#[test]
fn the_open_block_gathers_the_records_behind_two_waiting_blocks_and_the_queue_drains() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    open_flushing(&storage);
    let mut now = 1;
    storage.platform.ticks(&[Some(now)]);
    let ends = || {
        storage
            .with_suffix(|log| (log.head(), log.durable()))
            .unwrap()
    };
    let remove = |now| assert!(matches!(storage.probe_append(now), Some(Ok(_))));
    while ends().0 < 2 {
        remove(now);
    }
    let tries = || super::super::checkpoint::DELTA_TRIES.with(std::cell::Cell::get);
    let mut standing = Vec::new();
    for round in 0..6 {
        remove(now);
        now += 20;
        storage.platform.ticks(&[Some(now)]);
        tick(&mut dev.volume, &dev.control);
        let (head, durable) = ends();
        standing.push(head - durable);
        if round == 0 {
            let before = tries();
            dev.volume.stage_delta();
            assert_eq!(
                tries(),
                before,
                "the open block's flush time passed and block 0's write is outstanding"
            );
        }
    }
    assert_eq!(standing, [2, 1, 1, 1, 1, 1]);
    assert_eq!(ends(), (6, 5), "block 2 took the REMOVEs of three polls");
}

/// A log that turns, behind a settled floor four blocks under its region's end: the recovery I/O share refuses the
/// journal's block through 40 polls while one REMOVE comes each poll. The open block gathers the 40 records behind
/// the one waiting block, so the log refuses none, and behind the share's drain the blocks go out, the first past
/// the region's count on the unit of block 0.
#[test]
fn a_log_that_turns_takes_a_record_a_poll_while_the_share_refuses_its_block_and_none_is_refused() {
    use crate::storage::recovery::IoClass;
    use crate::storage::recovery::delta::UNIT_LEN;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    open_flushing(&storage);
    storage.with_suffix(|log| log.turns()).unwrap();
    let mut now = 1;
    storage.platform.ticks(&[Some(now)]);
    let ends = || {
        storage
            .with_suffix(|log| (log.head(), log.durable()))
            .unwrap()
    };
    // A poll at tick 0 drains nothing from the share's bucket, and one at `LATER` drains all of it.
    const LATER: u64 = 1 << 40;
    let mut poll = |dev: &mut Device<'_, '_>, refusing: bool, at: u64| {
        let taken = storage.probe_append(now);
        assert!(
            matches!(taken, Some(Ok(_))),
            "the record at {now}: {taken:?}"
        );
        now += 20;
        storage.platform.ticks(&[Some(now)]);
        if refusing {
            let (share, _) = dev.volume.recovery_io();
            for shift in (0..48).rev() {
                while share.admit(at, (UNIT_LEN as u64) << shift, IoClass::Suffix) {}
            }
        }
        dev.control.tick(64);
        let _ = (dev.volume).poll_storage(at, &mut Vec::with_capacity(16));
        // The store's part: the durable prefix certified and the reserved end eight blocks past it.
        let stepped = storage.with_suffix(|log| {
            let durable = log.durable();
            log.certified(durable);
            log.extend(durable + 8);
        });
        stepped.unwrap();
    };
    let region = prefix() - DELTA;
    while ends().1 < region - 4 {
        poll(&mut dev, false, 0);
    }
    (storage.with_suffix(|log| log.covered(region - 4))).unwrap();
    // The block in flight completes, and the next one sealed finds the bucket full.
    for _ in 0..3 {
        poll(&mut dev, true, 0);
    }
    let (waiting, durable) = ends();
    assert_eq!(waiting, durable + 1, "one sealed block waits for the share");
    for _ in 0..40 {
        poll(&mut dev, true, 0);
        assert_eq!(
            ends(),
            (waiting, durable),
            "one block waits and one gathers"
        );
    }
    while ends().1 < region + 2 {
        poll(&mut dev, false, LATER);
    }
    let written = delta_units(&dev.control);
    let (firsts, turned) = written.split_at(region as usize);
    let once: Vec<u64> = (DELTA..prefix()).collect();
    assert_eq!(firsts, &once[..], "the region's blocks, each once");
    assert_eq!(
        turned[..2],
        [DELTA, DELTA + 1],
        "the next two blocks on the units of blocks 0 and 1"
    );
}

#[test]
fn an_open_block_behind_a_failed_block_write_is_sealed_once_the_resent_block_persists() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    open_flushing(&storage);
    storage.platform.ticks(&[Some(1)]);
    let head = || storage.with_suffix(|log| log.head()).unwrap();
    assert!(matches!(storage.probe_append(1), Some(Ok(_))));
    storage.platform.ticks(&[Some(21)]);
    fail_first_write(&mut dev, 0);
    assert!(matches!(storage.probe_append(21), Some(Ok(_))));
    storage.platform.ticks(&[Some(41)]);
    tick(&mut dev.volume, &dev.control);
    assert_eq!(
        (head(), delta_units(&dev.control)),
        (1, vec![DELTA, DELTA]),
        "the poll resent block 0 and left the open block open"
    );
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(delta_units(&dev.control), [DELTA, DELTA, DELTA + 1]);
    assert_eq!(head(), 2);
}

/// The close's drain ends every mapping without recording a removal, so a successor's replay of the suffix keeps
/// the drained entries: the suffix tail and the log's head stand where they stood, no delta block follows the
/// drain, and the media's suffix still holds the entry's INSERT and no REMOVE.
#[test]
fn the_close_drain_records_no_removal() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut dev, head, written) = one_resident(&storage, &buffers);
    storage.close();
    let removed: usize = (0..16)
        .map(|_| {
            storage
                .close_service(&mut WorkBudget::new(1 << 16))
                .map_or(0, |report| report.removed)
        })
        .sum();
    assert_eq!(removed, 1, "the drain ended the mapping");
    assert_eq!(
        log(&storage),
        (0, head, true),
        "no removal was recorded and the suffix holds no record"
    );
    // The volume's delta writer gets its turns, so a record the drain appended would reach the media.
    for _ in 0..32 {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(log(&storage), (0, head, true));
    assert_eq!(
        delta_units(&dev.control),
        written,
        "no delta block follows the drain"
    );
    let records = media_records(&dev.control, head);
    assert!(
        matches!(records[..], [Record::Insert(_)]),
        "the drained entry stays in the recoverable set: {records:?}"
    );
}

/// An invalidation of the same mapping, in the drain's place, records one REMOVE with cause Invalidate: the
/// suffix tail is one past the removal's position in the open block, and the removal seals one block that the
/// device writes once. The readings that showed no removal after the drain show this one.
#[test]
fn an_invalidation_of_the_same_mapping_records_one_remove_with_cause_invalidate() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut dev, head, written) = one_resident(&storage, &buffers);
    let invalidated = storage
        .invalidate(&key(1), 4, &mut WorkBudget::new(1 << 20))
        .unwrap();
    assert!(invalidated.removed.is_some());
    assert_eq!(log(&storage).0, position(head, 0) + 1);
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(log(&storage).1, head + 1);
    assert_eq!(
        delta_units(&dev.control)[written.len()..],
        [DELTA + head],
        "the removal sealed one block and the device wrote it once"
    );
    let records = block_records(&dev.control, head);
    assert!(
        matches!(records[..], [Record::Remove { identity, cause: Cause::Invalidate }] if identity.key == key(1)),
        "{records:?}"
    );
    serve(&storage);
}

/// An eviction and an expiry of an open suffix each record one REMOVE with their own cause before
/// the mapping clears, leaving the suffix tail one past the removal's position at the log's head, and the
/// removed slot's units wait until that block persisted; with the log at its reserved
/// end, an expiry the suffix refuses keeps the entry a member, though new lookups no longer hit it, and maintenance
/// counts it as a suffix refusal, done until the suffix advances.
#[test]
fn an_eviction_and_an_expiry_record_their_removes_and_hold_their_slots_until_durable() {
    use super::super::super::evict::Commit;
    use super::super::super::evict_tests::generous;
    const SECOND: u64 = 1_000_000_000;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(expiring(&storage, &mut dev, 1, u64::MAX));
    let leased = expiring(&storage, &mut dev, 2, 5 * SECOND);
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let removal = |dev: &mut Device<'_, '_>, commit: Option<Commit>, cause: Cause, n: u8| {
        assert!(matches!(commit, Some(Commit::Evicted { .. })), "{commit:?}");
        let lsn = storage.with_suffix(|log| log.head()).unwrap();
        assert_eq!(
            log(&storage).0,
            position(lsn, 0) + 1,
            "the {cause:?} removal is recorded at the log's head"
        );
        serve(&storage);
        let free = units(&storage).0;
        fail_first_write(dev, lsn);
        for pass in 0.. {
            let prefix =
                (dev.volume.journal_words.prefix).load(std::sync::atomic::Ordering::Acquire);
            if prefix > lsn {
                break;
            }
            assert!(pass < 64, "the resent {cause:?} block persists");
            serve(&storage);
            assert_eq!(
                units(&storage).0,
                free,
                "the {cause:?} slot waits for its REMOVE block"
            );
            tick(&mut dev.volume, &dev.control);
        }
        assert!(
            matches!(block_records(&dev.control, lsn)[..],
                [Record::Remove { identity, cause: recorded }] if identity.key == key(n) && recorded == cause),
            "{:?}",
            block_records(&dev.control, lsn)
        );
        serve(&storage);
        assert!(
            units(&storage).0 > free,
            "the {cause:?} slot returned once its block persisted"
        );
        lsn
    };
    assert_eq!(log(&storage).0, 0, "no removal is recorded yet");
    // The lease keeps key 2 resident, so the hand's victim is key 1.
    let evicted = (0..4)
        .find_map(|_| {
            storage
                .evict_step(&mut generous(), |_, _| true)
                .unwrap()
                .commit
        })
        .filter(|commit| matches!(commit, Commit::Evicted { .. }));
    let evict_lsn = removal(&mut dev, evicted, Cause::Evict, 1);
    drop(leased);
    serve(&storage);
    assert_eq!(log(&storage).0, position(evict_lsn, 0) + 1);
    storage.platform.ticks(&[Some(10 * SECOND)]);
    storage.pool().ask_sweep();
    let expired = storage.expire_step(&mut generous()).unwrap().commit;
    let expire_lsn = removal(&mut dev, expired, Cause::Expire, 2);
    assert!(expire_lsn > evict_lsn);

    // At the reserved end the expiry is refused, the entry stays a member and maintenance counts the refusal.
    let marks = super::super::config::VolumeWatermarks {
        low_units: 4,
        min_free_slots: 1,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storage = super::sim_tests::storage_with(1, Some(marks));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 1);
    drop(expiring(&storage, &mut dev, 3, 5 * SECOND));
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let tail = storage
        .pool()
        .suffix_tail
        .load(std::sync::atomic::Ordering::Relaxed);
    storage.platform.ticks(&[Some(10 * SECOND)]);
    storage.pool().ask_sweep();
    assert_eq!(
        storage.expire_step(&mut generous()).unwrap().commit,
        Some(Commit::History)
    );
    storage.pool().ask_sweep();
    let maintained = storage.maintain(&mut WorkBudget::new(1 << 20)).unwrap();
    let super::super::super::Maintained::Open(report) = maintained else {
        panic!("{maintained:?}")
    };
    assert_eq!(report.suffix_refused, 1);
    assert!(
        report.expiry.done,
        "a suffix refusal is no contention to retry"
    );
    assert_eq!(
        storage
            .pool()
            .suffix_tail
            .load(std::sync::atomic::Ordering::Relaxed),
        tail
    );
    let mut reader = storage.register().unwrap();
    assert!(
        lookup(&mut reader, &key(3), 4).is_err(),
        "an expired entry no longer hits"
    );
    assert_eq!(
        storage
            .pool()
            .eligible
            .load(std::sync::atomic::Ordering::Relaxed),
        1,
        "it stays a member"
    );
}

/// The object the closed-return history evicts: the entry whose REMOVE's block never reaches the media.
const ENTRY: u8 = 1;
/// The object a lease keeps resident through the closed-return history.
const BYSTANDER: u8 = 2;
/// The closed-return history publishes `NEWEST` after `ENTRY` and evicts `ENTRY`. The successor of the
/// late-landing history publishes `NEWEST` after its refill and evicts the refill.
const NEWEST: u8 = 6;
/// The object of the open arm's refill, of the closed arm's refused fill and of the control's planted record.
const OTHER: u8 = 3;

/// The cut at which the closed arm's tenure crashes: the stage the crash follows. The stages run in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CrashAfter {
    /// Admission closes.
    Close,
    /// Slot service runs under the closed admission and returns the entry's slot.
    Return,
    /// A new fill and a reservation of the entry's size are attempted and refused.
    Refusal,
}

/// How the closed-return history goes on once the write of the REMOVE's block is held at the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReturnArm {
    /// Admission closes and the stages of [`CrashAfter`] run up to the one its cut names.
    Closed(CrashAfter),
    /// Admission stays open, a fill of the entry's size is published and slot service runs.
    OpenRefill,
    /// A reservation pauses before it tries the pool gate. Admission closes and slot service runs during the pause.
    Paused,
    /// Every stage of [`CrashAfter`] runs, and then a valid record of another key is written on the entry's
    /// extent: the write that a claim admitted after the close would make.
    Planted,
}

/// What a lookup of one key gave the successor: the read's status with the bytes it delivered, or the lookup's
/// refusal.
type Looked = Result<(ReadStatus, Vec<u8>), LookupError>;

/// What one closed-return history showed, in plain values that the tests judge once the fixtures are gone.
#[derive(Debug)]
struct ClosedReturn {
    arm: ReturnArm,
    /// Step 1: whether the store's record named the checkpoint of the tenure's pass, in place of the one it named
    /// before, with the tenure's suffix, and whether the media held the bystander's INSERT below the published
    /// cut and the entry's INSERT from that cut on, and no other record, once the suffix drained.
    recorded: bool,
    inserted: bool,
    /// Step 2: whether the eviction's victim was the entry, and the position word of the entry's slot behind
    /// it.
    evicted: bool,
    position: u64,
    /// Steps 2 and 4: whether the write of the REMOVE's block was submitted and held, and at the crash was the
    /// one command the device held, its bytes unmoved.
    held: bool,
    /// The LSN of the REMOVE's block, `Pool::suffix_tail` after the eviction, and the durable prefix at the
    /// crash.
    lsn: u64,
    tail: u64,
    prefix: u64,
    /// The units of the entry's extent.
    units: u64,
    /// The allocator's free units, the state of the entry's slot and the units of the entry's extent that the
    /// allocator's bitmap holds free: before step 2's slot service, after it, and after each stage of step 3, or
    /// in the open arm after the refill and its slot service.
    free: Vec<(u64, Option<SlotState>, u64)>,
    /// What one further slot-service call reported while admission was open, behind step 2's service and in the
    /// open arm behind the refill's: whether its allowance ran out, and the retired slots with no right left
    /// that it left waiting for the journal.
    waiting: Vec<(bool, usize)>,
    /// Step 3, open arm: whether the refill published.
    refilled: Option<bool>,
    /// Step 3, where the refusal stage ran: the refusals of the new fill and of the reservation.
    refused: Option<(Option<BeginError>, Option<ReserveError>)>,
    /// Step 4, at the crash: whether admission was closed, and the write commands the device accepted after the
    /// hold.
    closed: bool,
    writes: usize,
    /// After the crash: whether the media's unit of the REMOVE's block held zero bytes alone, as fresh media do,
    /// and whether the entry's extent held the bytes its fill wrote.
    absent: bool,
    kept: bool,
    /// Step 5: how the successor's warm load ended, and the units of the named checkpoint that failed a check
    /// or went unread.
    outcome: MetadataOutcome,
    damaged: (u32, u32),
    /// Step 6: what the successor's lookups of the entry and of the bystander gave, `None` when the load did
    /// not end open.
    entry: Option<Looked>,
    bystander: Option<Looked>,
}

/// The closed-return history. Its property is the closed case of EXCLUSION-BEFORE-REUSE of the `storage` module:
/// after a pool-gate holder observes the close, service returns held slots. No fill then gains the right to write
/// a returned extent without a read of the cutoff behind that close: a reservation reads it under the pool gate
/// before its claim commits, and a placed fill gets its writable owner only behind its revalidation's read. A
/// fill admitted ahead of the close writes the extents it already holds. `storage::recovery::durable::reusable`
/// decides the return: it admits a slot at zero rights when its call observed admission closed, whatever the
/// slot's position, and while admission is open it admits a slot whose position names a block only once that
/// block lies inside the durable prefix.
///
/// 1. A tenure over an open suffix publishes the bystander, which a lease keeps resident, and publishes a
///    checkpoint of it through the store double, whose record then names that checkpoint, its cut and the
///    tenure's suffix. The tenure publishes the entry, whose INSERT block persists at or above that cut.
/// 2. The entry is evicted, and the write of the REMOVE's block is held at the device; slot service runs.
/// 3. The history goes on as `arm` says.
/// 4. The tenure crashes: its device is dropped with no quiesce, so the held write never lands.
/// 5. The standby takes the volume over and loads warm from the store double's record.
/// 6. The successor looks the entry and the bystander up and reads them.
fn closed_return(arm: ReturnArm) -> ClosedReturn {
    use super::super::super::boundary_tests::free_runs;
    use super::super::super::evict::Commit;
    use super::super::super::evict_tests::generous;
    use super::super::super::owner::INTERPOSE_BEFORE_GATE_TRY;
    use super::super::super::publication_tests::{payload, reserved};
    use super::super::super::publish_tests::{TRIES, budget};
    use super::super::super::volume_fixture::{
        device_byte, extent, place, receive_all, record_bytes, writes,
    };
    use super::super::journal_tests::{position as slot_position, state as slot_state};
    thread_local! {
        static PAUSED: std::cell::Cell<Option<&'static Storage<TestPlatform>>> =
            const { std::cell::Cell::new(None) };
    }
    let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(storage(1)));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(storage, &buffers, 16);
    let media = dev.control.shared_media();
    let session = predecessor_session().get();
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let records = shard_store_with(named(), false, 4, (0, &[own]));
    // The volume's turns: its delta writer stages whatever the suffix holds for it.
    let turns = |dev: &mut Device<'_, '_>| (0..4).for_each(|_| tick(&mut dev.volume, &dev.control));

    // Step 1. The store double's record first names `named()`, a literal checkpoint that no tenure of this fixture
    // wrote, so the history publishes a pass of its own and the successor's load reads a checkpoint whose units
    // are on the media. The capture start seals the bystander's block, and a sealed block goes before a
    // checkpoint-unit write, so the suffix drains before the pass is published.
    let _resident = publish(storage, &mut dev, &key(BYSTANDER), &[BYSTANDER; 40]).unwrap();
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    settle(storage, &mut dev.volume, &dev.control);
    let mut host = client(&records);
    let record = super::super::super::store::Key::Shard(shard());
    let read = host.read::<ShardRecord>(record).unwrap();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
    let published = entry_cap::publish_pass(
        storage,
        &mut dev,
        (&mut host, &mut possible),
        (&read, Own::of(read.value()), Some(named())),
        (session, counter),
    );
    let published = published.value();
    let recorded = (published.checkpoint)
        .is_some_and(|now| (now.session, now.capture) == (session, counter))
        && published.ancestry.as_slice() == [own];
    let cut = published.cut;
    let lease = publish(storage, &mut dev, &key(ENTRY), &[ENTRY; 40]).unwrap();
    let id = lease.id();
    drop(lease);
    drop(publish(storage, &mut dev, &key(NEWEST), &[NEWEST; 40]).unwrap());
    settle(storage, &mut dev.volume, &dev.control);
    serve(storage);
    let lsn = log(storage).1;
    let inserts = |lsns: std::ops::Range<u64>| -> Vec<_> {
        (lsns.flat_map(|lsn| block_records(&dev.control, lsn)))
            .map(|record| match record {
                Record::Insert(insert) => Some(insert.key),
                _ => None,
            })
            .collect()
    };
    let inserted = inserts(0..cut) == [Some(key(BYSTANDER))]
        && inserts(cut..lsn) == [ENTRY, NEWEST].map(|n| Some(key(n)));
    let locator = storage.live_pool().unwrap().records()[id.slot_index()].locator();
    let written = extent(storage, &dev.control, locator);
    let (start, end) = (
        locator.start_unit(),
        locator.start_unit() + u64::from(locator.len_units()),
    );
    // The third reading is the bitmap's own: the units of the entry's extent that lie inside a free run. The
    // free-unit count and the slot's word alone would read the same for a return of another extent of this size.
    let sample = || {
        let on_extent: u64 = (free_runs(storage).into_iter())
            .map(|(at, len)| (at + len).min(end).saturating_sub(at.max(start)))
            .sum();
        (units(storage).0, slot_state(storage, id), on_extent)
    };
    // One slot-service call's report: whether its allowance ran out, and the retired slots it left waiting for
    // the journal.
    let service = || {
        let report = storage.service(&mut WorkBudget::new(1 << 10)).unwrap();
        (report.budget_exhausted, report.awaiting_journal)
    };

    // Step 2.
    let victim = (0..4).find_map(|_| {
        match storage
            .evict_step(&mut generous(), |_, _| true)
            .unwrap()
            .commit
        {
            Some(Commit::Evicted { victim, .. }) => Some(victim),
            _ => None,
        }
    });
    let tail = log(storage).0;
    let position = slot_position(storage, id.slot_index());
    let token = first_write(&mut dev, lsn);
    if let Some(token) = token {
        dev.control.hold(token);
    }
    let accepted = writes(&dev.control);
    let mut free = vec![sample()];
    serve(storage);
    // The slot is kept by a service that reached it and refused it on its unwritten block: the call reports it
    // waiting for the journal.
    let mut waiting = vec![service()];
    turns(&mut dev);
    free.push(sample());

    // Step 3. The open arm runs no stage, the control runs them all, and a closed arm stops behind the stage its
    // cut names.
    let mut refused = None;
    let stages: &[CrashAfter] = match arm {
        ReturnArm::OpenRefill | ReturnArm::Paused => &[],
        ReturnArm::Closed(_) | ReturnArm::Planted => {
            &[CrashAfter::Close, CrashAfter::Return, CrashAfter::Refusal]
        }
    };
    for &stage in stages {
        match stage {
            CrashAfter::Close => storage.close(),
            CrashAfter::Return => serve(storage),
            CrashAfter::Refusal => {
                let fill = storage.begin_fill(&key(OTHER), CacheVersion(0), TRIES, &mut budget());
                let claim = storage.reserve(Some(4), Some(40), &mut budget());
                refused = Some((fill.err(), claim.err()));
            }
        }
        // After the close the volume's delta writer still gets its turns, so the hold is what keeps the REMOVE's
        // block off the media.
        turns(&mut dev);
        free.push(sample());
        if arm == ReturnArm::Closed(stage) {
            break;
        }
    }
    let other = [OTHER; 40];
    let refilled = (arm == ReturnArm::OpenRefill).then(|| {
        // The held write stays outstanding through the refill, so the volume's ticks drive the fill's write to
        // its terminal.
        let published = reserved(storage, &key(OTHER), &other).is_ok_and(|mut fill| {
            let stream = payload(&key(OTHER), &other);
            receive_all(&mut fill, &mut dev.volume, &dev.control, &stream, 4096);
            turns(&mut dev);
            let published = fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget());
            published.is_ok()
        });
        serve(storage);
        waiting.push(service());
        free.push(sample());
        published
    });
    if arm == ReturnArm::Paused {
        let mut taken = Vec::new();
        let short = loop {
            match storage.reserve(Some(4), Some(40), &mut budget()) {
                Ok(reservation) => taken.push(reservation),
                Err(refusal) => break refusal,
            }
        };
        assert_eq!(
            (short, sample().2),
            (ReserveError::CleanReserve, 0),
            "premise: with {} reservations taken no free unit is left for one more claim",
            taken.len()
        );
        PAUSED.with(|paused| paused.set(Some(storage)));
        INTERPOSE_BEFORE_GATE_TRY.with(|hook| {
            hook.set(Some(|| {
                let storage = PAUSED.with(std::cell::Cell::take).unwrap();
                storage.close();
                serve(storage);
            }));
        });
        let claim = storage.reserve(Some(4), Some(40), &mut budget());
        assert!(
            INTERPOSE_BEFORE_GATE_TRY.with(|hook| hook.take().is_none()),
            "premise: the reservation tried the pool gate"
        );
        refused = Some((None, claim.err()));
        free.push(sample());
    }
    if arm == ReturnArm::Planted {
        let next = AllocationId::new(id.slot(), id.incarnation() + 1);
        let record = record_bytes(storage, key(OTHER), next, session, &key(OTHER)[..4], &other);
        place(storage, &dev.control, locator, &record);
    }

    // Step 4.
    let prefix = (dev.volume.journal_words.prefix).load(std::sync::atomic::Ordering::Acquire);
    let closed = storage.is_closed();
    let writes = writes(&dev.control) - accepted;
    let held = match dev.control.held()[..] {
        [command] => Some(command.token) == token && !command.moved,
        _ => false,
    };
    drop(dev);
    let (absent, kept) = {
        let media = media.borrow();
        let block = (DELTA + lsn) as usize * IO_UNIT;
        let at = device_byte(storage, locator);
        (
            media[block..block + IO_UNIT].iter().all(|byte| *byte == 0),
            media[at..at + written.len()] == written[..],
        )
    };

    // Steps 5 and 6.
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    let (outcome, damaged, entry, bystander) = takeover(
        &records,
        &media,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            let outcome = volume.metadata_outcome();
            let warm = volume.recovery_report().warm;
            let damaged = (warm.failed_units, warm.unread_units);
            if outcome != MetadataOutcome::Open {
                return (outcome, damaged, None, None);
            }
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            let mut looked = |n: u8| {
                lookup(&mut reader, &key(n), 4).map(|lease| {
                    let delivered = read_back(volume, control, &lease);
                    (delivered.status, delivered.bytes)
                })
            };
            let entry = looked(ENTRY);
            (outcome, damaged, Some(entry), Some(looked(BYSTANDER)))
        },
    );
    ClosedReturn {
        arm,
        recorded,
        inserted,
        evicted: victim == Some(id),
        position,
        held,
        lsn,
        tail,
        prefix,
        units: u64::from(locator.len_units()),
        free,
        waiting,
        refilled,
        refused,
        closed,
        writes,
        absent,
        kept,
        outcome,
        damaged,
        entry,
        bystander,
    }
}

/// Judges the first tenure and the successor's load of one closed-return history: the premises, then the slot
/// kept under open admission by a service that left it waiting for the journal and, under the closed one, its
/// return and the refusals, and last the writes the device accepted and the bytes of the entry's extent, which
/// only the control's plant changes.
fn judge_first_tenure(seen: &ClosedReturn) {
    assert!(
        seen.recorded && seen.inserted && seen.evicted && seen.units > 0,
        "premise: the store's record names the checkpoint of the tenure's pass and the tenure's suffix, the \
         media hold the bystander's INSERT below the published cut and the entry's INSERT at or above it, the \
         eviction took the entry, and the entry's extent holds a unit: {seen:?}"
    );
    assert!(
        seen.held
            && seen.position >> LSN_SHIFT == seen.lsn
            && seen.position.checked_add(1) == Some(seen.tail)
            && seen.prefix == seen.lsn
            && seen.absent,
        "premise: the write of the REMOVE's block is the one command the device holds at the crash, the slot's \
         position names that block and the log's tail is past the REMOVE, the durable prefix stands at the block, \
         and the crash leaves the block's unit as fresh media: {seen:?}"
    );
    assert_eq!(
        (seen.outcome, seen.damaged),
        (MetadataOutcome::Open, (0, 0)),
        "premise: the successor's load ends open and reads every unit of the named checkpoint: {seen:?}"
    );
    let (before, _, _) = seen.free[0];
    let retired = (before, Some(SlotState::Retired), 0);
    let returned = (before + seen.units, Some(SlotState::Free), seen.units);
    let free = match seen.arm {
        ReturnArm::Closed(CrashAfter::Close) => vec![retired; 3],
        ReturnArm::Closed(CrashAfter::Return) => vec![retired, retired, retired, returned],
        ReturnArm::Closed(CrashAfter::Refusal) | ReturnArm::Planted => {
            vec![retired, retired, retired, returned, returned]
        }
        ReturnArm::OpenRefill => {
            assert!(
                before >= seen.units,
                "premise: the free units ahead of the refill hold an extent of the entry's size: {seen:?}"
            );
            vec![retired, retired, (before - seen.units, retired.1, 0)]
        }
        ReturnArm::Paused => unreachable!("the paused arm has its own judge"),
    };
    assert_eq!(
        seen.free, free,
        "slot service keeps the entry's slot retired and its units held while admission is open, where a refill \
         takes other units; under the closed admission it frees the slot and the units of the entry's extent, \
         and they stay free behind the refused claims: {seen:?}"
    );
    let open = seen.arm == ReturnArm::OpenRefill;
    assert_eq!(
        seen.waiting,
        vec![(false, 1); 1 + usize::from(open)],
        "while admission is open a whole slot-service call leaves one retired slot, the entry's, waiting for \
         the journal, behind the hold and behind the open arm's refill: {seen:?}"
    );
    let refusing = matches!(
        seen.arm,
        ReturnArm::Closed(CrashAfter::Refusal) | ReturnArm::Planted
    );
    let refusals = (Some(BeginError::Closed), Some(ReserveError::Closed));
    assert_eq!(
        (seen.closed, seen.refilled, seen.refused),
        (!open, open.then_some(true), refusing.then_some(refusals)),
        "admission is closed at the crash of a closed arm, the open arm's refill publishes, and behind the \
         closed return a new fill and a reservation refuse as closed: {seen:?}"
    );
    assert_eq!(
        seen.writes,
        usize::from(open),
        "behind the hold the device accepts no write command under the closed admission and the refill's one \
         write under the open one: {seen:?}"
    );
    assert_eq!(
        seen.kept,
        seen.arm != ReturnArm::Planted,
        "the entry's extent holds the bytes its fill wrote, in every arm but the control's plant: {seen:?}"
    );
}

/// A complete read of the bytes the fill of `key(n)` published.
fn complete(n: u8) -> Option<Looked> {
    Some(Ok((ReadStatus::Complete, bytes(&key(n), &[n; 40]))))
}

/// Judges one closed-return history. Step 6's claims come first, so a run in which a record of another key
/// reached the entry's extent fails through what the successor read; [`judge_first_tenure`] follows, whose count
/// of the write commands the device accepted rejects a write that left that read as it was. Equal bytes are the
/// claim that a read delivered no byte of another key.
fn judge_closed_return(seen: &ClosedReturn) {
    assert_eq!(
        seen.entry,
        complete(ENTRY),
        "the successor's read of the entry is complete with its published bytes: {seen:?}"
    );
    assert_eq!(
        seen.bystander,
        complete(BYSTANDER),
        "the successor's read of the bystander is complete with its own bytes: {seen:?}"
    );
    judge_first_tenure(seen);
}

/// The closed return at each of its three cuts: after the close, after the slot service that frees the entry's
/// slot and units while its REMOVE's block is absent from the media, and after the refused fill and
/// reservation. At every cut the device accepted no write after the hold and the entry's extent holds the bytes
/// its fill wrote, and the successor's load restores the entry and reads its published bytes while the
/// bystander reads its own. A cut whose stage did not run fails its own reading: the closed admission, the
/// freed slot, or the two refusals.
#[test]
fn a_slot_returned_under_closed_admission_takes_no_claim_and_the_next_tenure_loads_its_entry_intact()
 {
    for cut in [CrashAfter::Close, CrashAfter::Return, CrashAfter::Refusal] {
        judge_closed_return(&closed_return(ReturnArm::Closed(cut)));
    }
}

#[test]
fn a_reservation_paused_ahead_of_its_gate_try_takes_no_extent_that_a_closed_service_returned() {
    let seen = closed_return(ReturnArm::Paused);
    assert!(
        seen.held && seen.absent && seen.evicted && seen.units > 0,
        "premise: the REMOVE's block never left the device's hold: {seen:?}"
    );
    let [_, open, behind] = seen.free[..] else {
        panic!("premise: two samples under open admission and one behind the claim: {seen:?}");
    };
    assert_eq!(
        (open.1, open.2),
        (Some(SlotState::Retired), 0),
        "premise: service under open admission keeps the entry's slot and extent: {seen:?}"
    );
    assert_eq!(
        seen.refused,
        Some((None, Some(ReserveError::Closed))),
        "the claim that tried the gate behind the close is refused: {seen:?}"
    );
    assert_eq!(
        (behind.1, behind.2),
        (Some(SlotState::Free), seen.units),
        "the closed service returned the entry's extent and the claim left it free: {seen:?}"
    );
    assert_eq!(
        (seen.closed, seen.writes, seen.kept),
        (true, 0, true),
        "{seen:?}"
    );
    assert_eq!(seen.entry, complete(ENTRY), "{seen:?}");
    assert_eq!(seen.bystander, complete(BYSTANDER), "{seen:?}");
}

/// The sibling under open admission: slot service keeps the entry's slot while its REMOVE's block is not
/// durable, so a refill of the entry's size takes other units, and the successor's load restores the entry and
/// reads its published bytes. A slot service that returned the slot here would hand the entry's extent to the
/// refill, and the successor's read of the entry would fail.
#[test]
fn a_slot_kept_under_open_admission_gives_a_refill_other_units_and_its_entry_loads_intact() {
    judge_closed_return(&closed_return(ReturnArm::OpenRefill));
}

/// Planted defect: behind the closed return a valid record of another key lies on the entry's extent, as a
/// claim admitted after the close would write it. The first tenure and the load pass their judgment, the
/// successor restores the entry and its read ends in the header's key refusal with no byte delivered while the
/// bystander reads its own bytes, and step 6's byte comparison rejects that read.
#[test]
#[should_panic(expected = "the successor's read of the entry is complete with its published bytes")]
fn negative_control_a_record_of_another_key_on_the_returned_extent_fails_the_successors_read() {
    let seen = closed_return(ReturnArm::Planted);
    judge_first_tenure(&seen);
    let planted = Some(Ok((
        ReadStatus::HeaderMismatch(HeaderMismatch::Key),
        Vec::new(),
    )));
    assert_eq!(
        (&seen.entry, &seen.bystander),
        (&planted, &complete(BYSTANDER)),
        "premise: the read of the planted extent ends in the header's key refusal with no byte, and the \
         bystander reads its own bytes: {seen:?}"
    );
    judge_closed_return(&seen);
}

/// The key the late-landing history's first tenure fills through its suffix, in the block that lands late.
const LATE: u8 = 4;
/// The member of the first tenure's checkpoint whose replacement that block holds beside the fill.
const REPLACED: u8 = 5;
/// The body of the replacement, and the body of the successor's refill of [`LATE`].
const REPLACEMENT: [u8; 40] = [0x55; 40];
const REFILL: [u8; 40] = [0x77; 40];

/// Where the first tenure of the late-landing history held one of the two entries of its late block, and what the
/// third tenure holds there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LatePlace {
    /// The entry's slot and the units of its extent in the first tenure's pool.
    slot: usize,
    units: u64,
    /// Whether the third tenure's pool reads that slot resident, and the units of that extent its allocator's
    /// bitmap holds free.
    resident: bool,
    free: u64,
}

/// What the third tenure of one late-landing history showed, in plain values that the tests judge once the
/// fixtures are gone.
#[derive(Debug)]
struct LateLanding {
    /// How the third tenure's warm load ended.
    outcome: MetadataOutcome,
    /// What its lookups of the late key, of the replaced member and of the bystander gave, `None` when the load
    /// did not end open.
    late: Option<Looked>,
    replaced: Option<Looked>,
    bystander: Option<Looked>,
    /// The places of the late block's INSERT and of its REPLACE's new entry, `None` when the load did not end
    /// open.
    insert: Option<LatePlace>,
    replacement: Option<LatePlace>,
}

/// The late-landing history: a block that a tenure wrote reaches the media after its successor's warm load. Its
/// property is CLOSED-TAIL of `storage::recovery::delta_replay`, as far as it concerns an insert: once a later
/// suffix of another session follows a suffix, no later load applies an INSERT, or the inserting half of a
/// REPLACE, of a block of that suffix at or above its certified end, whenever the block reached the media.
///
/// 1. A tenure over an open suffix publishes the bystander and the member, and a checkpoint of both through the
///    store double, whose record then names that checkpoint, its cut and the tenure's suffix.
/// 2. The tenure publishes the late key and a replacement of the member. Both are acknowledged and served. Their
///    INSERT and REPLACE seal as one block, and the write of that block is held at the device.
/// 3. The tenure is lost: its device is dropped with no quiesce, and the held write has moved no byte.
/// 4. The standby takes the volume over and loads warm. The block's unit holds no block, so the load takes it for
///    the tail and installs neither record. The successor certifies the first tenure's suffix at that block,
///    records its own suffix and opens its log.
/// 5. The late key misses. The successor fills it again, on units that neither entry of the late block held, and
///    evicts that refill. Its INSERT and its REMOVE land in the successor's own suffix.
/// 6. With `lands`, the bytes of the held write are copied onto the block's unit of the shared media. The simulated
///    device lands no held write behind the next attach, so the history scripts the late landing by hand.
/// 7. The successor is lost. It published no checkpoint.
/// 8. A fresh host takes the volume over and loads warm.
/// 9. The third tenure looks the late key, the member and the bystander up, and reads the slots and the units the
///    first tenure's two late entries held.
///
/// Steps 1 to 7 are premises, which the history asserts as it runs: they read the same with and without a
/// replay that applies the late block. The returned value is what step 9 read.
fn late_landing(lands: bool) -> LateLanding {
    use super::super::super::boundary_tests::free_runs;
    use super::super::super::evict::Commit;
    use super::super::super::evict_tests::generous;
    use super::super::super::publication_tests::{DEADLINE, filled, reserved};
    use super::super::super::publish_tests::{TRIES, budget};
    use super::super::super::recovery::delta::identity_of;
    use super::super::super::store::Key;
    use super::sim_tests::{fill_beside, range_records};
    use crate::failover::takeover::tests::{d_host, designate_fresh_host};
    /// The slot of `id` in `storage`'s pool, and the first unit and the units of that slot's extent.
    fn place(storage: &Storage<TestPlatform>, id: AllocationId) -> (usize, u64, u64) {
        let locator = storage.live_pool().unwrap().records()[id.slot_index()].locator();
        let units = u64::from(locator.len_units());
        (id.slot_index(), locator.start_unit(), units)
    }
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let media = dev.control.shared_media();
    let session = predecessor_session().get();
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let records = shard_store_with(named(), false, 4, (0, &[own]));
    let first = |n: u8| bytes(&key(n), &[n; 40]);

    // Step 1. The store double's record first names `named()`, which no tenure of this fixture wrote, so the
    // tenure publishes a pass of its own and each later load reads a checkpoint whose units are on the media.
    for n in [BYSTANDER, REPLACED] {
        drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    let mut host = client(&records);
    let read = host.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
    let published = entry_cap::publish_pass(
        &storage,
        &mut dev,
        (&mut host, &mut possible),
        (&read, Own::of(read.value()), Some(named())),
        (session, counter),
    );
    let lsn = log(&storage).1;
    assert_eq!(
        (published.value().cut, published.value().ancestry.as_slice()),
        (lsn, &[own][..]),
        "premise: the record names the tenure's suffix above the cut of its pass, the log's head"
    );

    // Step 2. Both payloads are written ahead of either publication, so no tick falls between the two appends and
    // their records share the open block, which seals as the block of LSN `lsn`.
    let member = {
        let mut reader = storage.register().unwrap();
        lookup(&mut reader, &key(REPLACED), 4).unwrap().id()
    };
    let insert = filled(&storage, &mut dev, &key(LATE), &[LATE; 40]);
    let replace = filled(&storage, &mut dev, &key(REPLACED), &REPLACEMENT);
    let insert = insert
        .publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())
        .expect("premise: the late key's fill is acknowledged");
    let replace = replace
        .publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())
        .expect("premise: the member's replacement is acknowledged");
    let placed = [place(&storage, insert.id()), place(&storage, replace.id())];
    assert!(
        placed[0].0 != placed[1].0
            && (placed.iter()).all(|at| at.0 != member.slot_index() && at.2 > 0),
        "premise: the two late entries hold slots of their own beside the member's: {placed:?}"
    );
    drop((insert, replace));
    let token = first_write(&mut dev, lsn).expect("premise: the late block's write is submitted");
    dev.control.hold(token);
    let late = dev.control.submitted(token);
    let late = late.expect("premise: the held write carries its bytes");
    let block = (DELTA + lsn) as usize * IO_UNIT;
    assert!(
        submitted(&dev.control, Operation::Write).contains(&(token, block as u64))
            && late.len() == IO_UNIT,
        "premise: the held write is the one unit of the late block"
    );
    assert_eq!(
        [LATE, REPLACED].map(|n| served(&storage, &mut dev.volume, &dev.control, &key(n))),
        [Some(first(LATE)), Some(bytes(&key(REPLACED), &REPLACEMENT))],
        "premise: the tenure serves both publications of the late block"
    );

    // Step 3.
    let held = dev.control.held();
    assert!(
        matches!(held.as_slice(), [command] if command.token == token && !command.moved),
        "premise: at the loss the late block's write is the one command the device holds, its bytes unmoved: \
         {held:?}"
    );
    drop(dev);
    assert!(
        media.borrow()[block..block + IO_UNIT]
            .iter()
            .all(|byte| *byte == 0),
        "premise: the late block's unit holds no byte of the tenure"
    );

    // Steps 4 to 7.
    let reservation = a_holds_c_registered();
    let mut card = Card::new(c_pair(), &reservation);
    takeover(
        &records,
        &media,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            let outcome = volume.metadata_outcome();
            assert_eq!(
                outcome,
                MetadataOutcome::Open,
                "premise: the successor loads warm"
            );
            live(storage, volume);
            assert_eq!(
                [LATE, REPLACED].map(|n| served(storage, volume, control, &key(n))),
                [None, Some(first(REPLACED))],
                "premise: the successor's load took the late block's unit for the tail and installed neither \
                 record of it"
            );
            let ends = (volume.certified()).expect("the load committed");
            let successor = volume.authority.session().get();
            let mut host = client(&records);
            let read = host.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            let named = read.value().checkpoint;
            let mut possible = PossiblyNamed::new((shard(), successor), layout(), named);
            let bounds = SuffixBounds {
                limits: SUFFIX_LIMITS,
                step: 4,
                margin: 1,
            };
            let target = Own::of(read.value());
            let (read, opened) = open_loaded_under_refused_bounds(
                &mut host,
                &mut possible,
                (read, target),
                (storage, &ends),
                bounds,
            )
            .0
            .expect("premise: the successor's suffix is recorded");
            let chain = read.value().ancestry.as_slice();
            let certified = Suffix {
                certified: lsn,
                ..own
            };
            assert!(
                opened
                    && ends.as_slice() == [(session, lsn)]
                    && matches!(chain, [older, newer] if *older == certified && newer.session == successor),
                "premise: the successor certifies the first tenure's suffix at the late block, records its own \
                 suffix behind it and opens its log: {ends:?} {chain:?}"
            );
            let start = chain[1].start;

            // Step 5. Two reservations that are never published take the lowest free units, which the late
            // entries held, so the refill's payload lands beside them and leaves their bytes on the media.
            let aside = [ENTRY, OTHER].map(|n| {
                reserved(storage, &key(n), &[n; 40])
                    .expect("premise: a reservation beside the refill")
            });
            let late_key = key(LATE);
            let refilled = fill_beside(storage, volume, control, &late_key, (&late_key, &REFILL));
            let newest = key(NEWEST);
            let newer = fill_beside(storage, volume, control, &newest, (&newest, &REFILL));
            drop(aside);
            assert_eq!(
                (refilled, newer.1),
                ((Some(LookupError::Missing), Ok(())), Ok(())),
                "premise: the late key misses, and the successor's refill of it and its fill behind that \
                 refill are acknowledged"
            );
            let mut reader = storage.register().unwrap();
            let refill =
                lookup(&mut reader, &late_key, 4).expect("premise: the refill is resident");
            let (id, taken) = (refill.id(), place(storage, refill.id()));
            drop(refill);
            let apart = |held: &(usize, u64, u64)| {
                held.1 + held.2 <= taken.1 || taken.1 + taken.2 <= held.1
            };
            assert!(
                placed.iter().all(apart),
                "premise: the refill's extent holds no unit of either late entry: {taken:?} beside {placed:?}"
            );
            // A lease keeps each restored object out of the eviction's reach.
            let kept = [BYSTANDER, REPLACED].map(|n| {
                lookup(&mut reader, &key(n), 4).expect("premise: the restored object is resident")
            });
            let victim = (0..8).find_map(|_| {
                let step = storage.evict_step(&mut generous(), |_, _| true);
                match step.unwrap().commit {
                    Some(Commit::Evicted { victim, .. }) => Some(victim),
                    _ => None,
                }
            });
            assert_eq!(victim, Some(id), "premise: the successor evicts its refill");
            drop((kept, reader));
            settle(storage, volume, control);
            serve(storage);
            let durable = storage.with_suffix(|log| log.durable()).unwrap();
            let landed = range_records(&media.borrow(), successor, start..durable);
            assert!(
                matches!(&landed[..], [Record::Insert(entry), Record::Insert(newer), Record::Remove { identity, .. }]
                    if entry.key == late_key && newer.key == newest && *identity == identity_of(entry)),
                "premise: the successor's suffix holds, on the media, the INSERT of its refill, the INSERT of \
                 its fill behind that refill and the REMOVE that names that refill alone: {landed:?}"
            );

            // Step 6.
            if lands {
                media.borrow_mut()[block..block + IO_UNIT].copy_from_slice(&late);
                let landed = range_records(&media.borrow(), session, lsn..lsn + 1);
                assert!(
                    matches!(&landed[..], [Record::Insert(entry), Record::Replace { old, new, .. }]
                        if entry.key == late_key && old.key == key(REPLACED) && new.key == key(REPLACED)),
                    "premise: the landed unit decodes as the first tenure's block of the late INSERT and the \
                     REPLACE: {landed:?}"
                );
            }
            assert_eq!(
                [LATE, REPLACED].map(|n| served(storage, volume, control, &key(n))),
                [None, Some(first(REPLACED))],
                "premise: behind the eviction and the landing the late key misses and the member serves its \
                 first publication"
            );
        },
    );

    // Steps 8 and 9.
    let fresh = designate_fresh_host(&records);
    let mut card = Card::new(fresh.pair(), &reservation);
    let local = restart_tests::Stored(Ok(fresh));
    takeover(
        &records,
        &media,
        (d_host(), &mut card, &local),
        |storage, volume, control| {
            load(volume, control);
            let mut seen = LateLanding {
                outcome: volume.metadata_outcome(),
                late: None,
                replaced: None,
                bystander: None,
                insert: None,
                replacement: None,
            };
            if seen.outcome != MetadataOutcome::Open {
                return seen;
            }
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            let mut looked = |n: u8| {
                let lease = lookup(&mut reader, &key(n), 4);
                Some(lease.map(|lease| {
                    let delivered = read_back(volume, control, &lease);
                    (delivered.status, delivered.bytes)
                }))
            };
            (seen.late, seen.replaced, seen.bystander) =
                (looked(LATE), looked(REPLACED), looked(BYSTANDER));
            let mut facts = Vec::new();
            (storage.slot_facts_into(&mut facts)).expect("premise: a live pool");
            let free = free_runs(storage);
            let read = |(slot, start, units): (usize, u64, u64)| LatePlace {
                slot,
                units,
                resident: facts[slot].resident,
                free: (free.iter())
                    .map(|&(at, len)| (at + len).min(start + units).saturating_sub(at.max(start)))
                    .sum(),
            };
            (seen.insert, seen.replacement) = (Some(read(placed[0])), Some(read(placed[1])));
            seen
        },
    )
}

/// Judges the INSERT of the late block at the third tenure of one late-landing history: the load is installable
/// and the bystander serves its own bytes, the late key misses, and the slot and the units the first tenure's
/// entry held are free.
fn judge_late_insert(seen: &LateLanding) {
    assert_eq!(
        (seen.outcome, &seen.bystander),
        (MetadataOutcome::Open, &complete(BYSTANDER)),
        "the third tenure's load is installable and the bystander serves its own bytes: {seen:?}"
    );
    assert_eq!(
        seen.late,
        Some(Err(LookupError::Missing)),
        "the third tenure applies no INSERT of the late block, so the late key misses: {seen:?}"
    );
    let held = seen.insert.expect("an open load reads the entry's place");
    assert_eq!(
        (held.resident, held.free),
        (false, held.units),
        "the slot and the units the late INSERT's entry held are free at the third tenure: {seen:?}"
    );
}

/// Judges the inserting half of the late block's REPLACE at the third tenure: the member's read delivers no bytes
/// of the replacement, and the slot and the units the replacement's entry held are free. It judges nothing of the
/// REPLACE's removing half: what the member's key answers at the third tenure is no claim of this history.
fn judge_late_replace(seen: &LateLanding) {
    assert_eq!(
        seen.outcome,
        MetadataOutcome::Open,
        "the third tenure's load is installable: {seen:?}"
    );
    let delivered = (seen.replaced.as_ref())
        .and_then(|looked| looked.as_ref().ok())
        .map(|(_, delivered)| delivered.as_slice());
    assert_ne!(
        delivered,
        Some(&bytes(&key(REPLACED), &REPLACEMENT)[..]),
        "the third tenure applies no inserting half of the late block's REPLACE, so the member's read delivers \
         no bytes of the replacement: {seen:?}"
    );
    let held = seen
        .replacement
        .expect("an open load reads the entry's place");
    assert_eq!(
        (held.resident, held.free),
        (false, held.units),
        "the slot and the units the replacement's entry held are free at the third tenure: {seen:?}"
    );
}

/// A block of a predecessor that lands after its successor's warm load is not applied by the next load: the
/// first tenure's INSERT of a new key and its REPLACE of a checkpoint member seal as one block, whose write the
/// device holds through the tenure's loss and whose bytes reach the media only behind the successor's load, its
/// certification of the first tenure's suffix and its own refill and eviction of the new key. The third tenure's
/// load is installable, the new key misses, and neither entry of the late block holds a slot or a unit. The
/// sibling whose block never lands reads the same.
#[test]
fn a_predecessors_block_that_lands_after_its_successors_load_is_not_applied_by_the_next_load() {
    for lands in [true, false] {
        let seen = late_landing(lands);
        judge_late_insert(&seen);
        judge_late_replace(&seen);
    }
}

/// The late-landing history under the replay's planted `OpenTail`, which reads the first tenure's suffix over its
/// recorded range: the third tenure's load applies the late block, and each judgment fails at its assertion on
/// the insert the load applied. The successor's REMOVE names its own refill alone, so the first tenure's entry of
/// the new key is live again.
#[test]
fn control_with_the_closed_suffix_read_the_next_load_applies_the_inserts_of_the_late_block() {
    use super::super::super::recovery::delta_replay_tests::open_tail;
    let failed = open_tail(|| judge_late_insert(&late_landing(true)));
    assert!(
        failed.contains("the third tenure applies no INSERT of the late block"),
        "under the replay's plant OpenTail the history fails at its assertion that the late key misses: {failed}"
    );
    let failed = open_tail(|| judge_late_replace(&late_landing(true)));
    assert!(
        failed.contains("the third tenure applies no inserting half of the late block"),
        "under the replay's plant OpenTail the history fails at its assertion on the replacement's bytes: \
         {failed}"
    );
}

/// The key a successor publishes in its own suffix in the histories of a recorded attempt that lands again.
const SUCCESSORS: u8 = 6;

/// The successor certifies the predecessor suffixes its committed load raised, records its own suffix behind them
/// in the store and opens its log, through the checked opening and under the least bounds its admission takes: a
/// step of [`SuffixBounds::least_region`] blocks and a margin of one block less. Returns the set that holds the
/// record's checkpoint and the first LSN of the successor's suffix.
fn follow_on<D: Disk>(
    storage: &Storage<TestPlatform>,
    volume: &mut super::super::Volume<'_, '_, TestPlatform, D>,
    records: &Shared,
) -> (PossiblyNamed, u64) {
    use super::super::super::store::Key;
    let ends = (volume.certified()).expect("premise: the successor's load committed");
    let successor = volume.authority.session().get();
    let mut host = client(records);
    let read = host.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let mut possible = PossiblyNamed::new((shard(), successor), layout(), read.value().checkpoint);
    let step = SuffixBounds::least_region();
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step,
        margin: step - 1,
    };
    let target = Own::of(read.value());
    let (read, opened) = open_loaded(
        &mut host,
        &mut possible,
        (read, target),
        (storage, &ends),
        bounds,
    )
    .0
    .expect("premise: the successor's suffix is recorded under bounds its admission takes");
    let chain = read.value().ancestry.as_slice();
    let own = chain.last().filter(|last| last.session == successor);
    assert!(
        opened && own.is_some(),
        "premise: the successor records its own suffix behind its predecessor's and opens its log: {chain:?}"
    );
    (possible, own.unwrap().start)
}

/// Publishes a pass of the resident set of `volume`'s tenure over the store's record, through
/// [`entry_cap::publish_pass_on`], and returns the record the store then holds, which names the pass.
fn published_pass<'s, D: Disk>(
    storage: &'s Storage<TestPlatform>,
    (volume, control): (
        &mut super::super::Volume<'s, '_, TestPlatform, D>,
        &SimControl,
    ),
    (records, possible): (&Shared, &mut PossiblyNamed),
) -> ShardRecord {
    use super::super::super::store::Key;
    let session = volume.authority.session().get();
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    settle(storage, volume, control);
    let mut host = client(records);
    let read = host.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let known = read.value().checkpoint;
    let published = entry_cap::publish_pass_on(
        storage,
        (volume, control),
        (&mut host, possible),
        (&read, Own::of(read.value()), known),
        (session, counter),
    );
    let record = *published.value();
    assert!(
        matches!(record.checkpoint, Some(named) if named.session == session),
        "premise: the record names the tenure's pass: {record:?}"
    );
    record
}

/// The successor's first own change: it fills [`SUCCESSORS`], which missed, the fill is acknowledged, and the
/// media hold its INSERT as the one block of the successor's suffix, whose first LSN is `start`.
fn successor_fill<'s, D: Disk>(
    storage: &'s Storage<TestPlatform>,
    (volume, control): (
        &mut super::super::Volume<'s, '_, TestPlatform, D>,
        &SimControl,
    ),
    (media, start): (&super::super::super::device::sim::Media, u64),
) {
    use super::sim_tests::{fill_beside, range_records};
    let successor = volume.authority.session().get();
    let own_key = key(SUCCESSORS);
    let filled = fill_beside(storage, volume, control, &own_key, (&own_key, &REFILL));
    assert_eq!(
        filled,
        (Some(LookupError::Missing), Ok(())),
        "premise: the successor's own fill is acknowledged"
    );
    settle(storage, volume, control);
    serve(storage);
    let durable = storage.with_suffix(|log| log.durable()).unwrap();
    let written = range_records(&media.borrow(), successor, start..durable);
    assert!(
        matches!(&written[..], [Record::Insert(entry)] if entry.key == own_key),
        "premise: the successor's suffix holds, on the media, the INSERT of its own fill: {written:?}"
    );
}

/// What the successor of one late-last-block history showed, in plain values that the test judges once the
/// fixtures are gone.
#[derive(Debug)]
struct LateLast {
    /// What the bystander, the member and the late key served at the successor's `Live`, and behind the landing.
    loaded: [Option<Vec<u8>>; 3],
    landed: [Option<Vec<u8>>; 3],
    /// The blocks of the first two LSNs of the successor's own suffix as the media holds them behind its second
    /// fill, `None` for a unit that does not decode as that block, that fill's lookup and outcome, and what the
    /// successor's two keys then served.
    suffix: [Option<Vec<Record>>; 2],
    refilled: (
        Option<LookupError>,
        Result<(), super::sim_tests::FillRefused>,
    ),
    own: [Option<Vec<u8>>; 2],
    /// The keys the units of the checkpoint the successor published behind the landing hold on the media.
    checkpoint: Vec<[u8; 32]>,
}

/// The last suffix block of a tenure, held at the device, lands after the next tenure's warm load has ended. What
/// this history holds is what that next tenure does behind the landing, under NoPredecessorEffectAfterFB of
/// `failover::restart`: the block stands at or above the end that load's tenure certifies, and the tenure serves
/// and records behind the landing as it did ahead of it. What a later warm load
/// applies from the late block is no claim of this history, and
/// [`a_predecessors_block_that_lands_after_its_successors_load_is_not_applied_by_the_next_load`] holds that.
///
/// 1. A tenure over an open suffix turns its device's recording of write attempts on, publishes the bystander and
///    the member, and publishes a checkpoint of both through the store double.
/// 2. The tenure publishes the late key and a replacement of the member. Their INSERT and REPLACE seal as one
///    block, the last the tenure writes. The device recorded that write as an attempt, which the history asserts,
///    and held it: the history puts the unit's earlier bytes back, so the write has moved no byte at the loss.
/// 3. The tenure is lost. The standby takes the volume over and loads warm to `Live`: the block's unit holds no
///    block, so the load installs neither record. The successor records its own suffix, opens its log and fills a
///    key of its own, whose INSERT lands as the first block of its suffix.
/// 4. With `lands`, the recorded attempt lands again on the shared media at its own address.
/// 5. The successor looks its three keys up again, fills a second key of its own, whose INSERT follows the first
///    in its suffix on the media, and publishes a checkpoint of its resident set through the store double.
///
/// Steps 1 to 4 are premises, which the history asserts as it runs. The returned value is what the successor read
/// at step 3 and what step 5 read. Step 5 also judges through its helpers: a read that does not complete, a pass
/// that does not publish and a checkpoint unit that does not decode stop the history there, and each such stop
/// is a failure of what the history holds.
fn late_last_block(lands: bool) -> LateLast {
    use super::super::super::publication_tests::{DEADLINE, filled};
    use super::super::super::publish_tests::{TRIES, budget};
    use super::sim_tests::{
        block_unit, checkpoint_entries, fill_beside, range_records, whole_block_records,
    };
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    dev.control.record_attempts();
    let media = dev.control.shared_media();
    let session = predecessor_session().get();
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let records = shard_store_with(named(), false, 4, (0, &[own]));

    // Step 1.
    for n in [BYSTANDER, REPLACED] {
        drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
    let published = published_pass(
        &storage,
        (&mut dev.volume, &dev.control),
        (&records, &mut possible),
    );
    let lsn = log(&storage).1;
    assert_eq!(
        (published.cut, published.ancestry.as_slice()),
        (lsn, &[own][..]),
        "premise: the record names the tenure's suffix above the cut of its pass, the log's head"
    );

    // Step 2. Both payloads are written ahead of either publication, so their records share the open block.
    let block = (DELTA + lsn) as usize * IO_UNIT;
    let earlier = media.borrow()[block..block + IO_UNIT].to_vec();
    let insert = filled(&storage, &mut dev, &key(LATE), &[LATE; 40]);
    let replace = filled(&storage, &mut dev, &key(REPLACED), &REPLACEMENT);
    drop(
        insert
            .publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())
            .expect("premise: the late key's fill is acknowledged"),
    );
    drop(
        replace
            .publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())
            .expect("premise: the member's replacement is acknowledged"),
    );
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(
        log(&storage).1,
        lsn + 1,
        "premise: the block of the two records is the last the tenure writes"
    );
    let late = (dev.control.attempts().into_iter())
        .rfind(|attempt| attempt.covers(DELTA + lsn))
        .expect("premise: the device recorded the late block's write as an attempt");
    let held = whole_block_records(&late.bytes, session, lsn);
    assert!(
        late.start == block as u64
            && matches!(held.as_deref(), Some([Record::Insert(entry), Record::Replace { old, new, .. }])
                if entry.key == key(LATE) && old.key == key(REPLACED) && new.key == key(REPLACED)),
        "premise: the recorded attempt is the one unit of the tenure's block of the late INSERT and the \
         REPLACE: {held:?}"
    );
    media.borrow_mut()[block..block + IO_UNIT].copy_from_slice(&earlier);

    // Step 3.
    drop(dev);
    let reservation = a_holds_c_registered();
    let mut card = Card::new(c_pair(), &reservation);
    takeover(
        &records,
        &media,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Open,
                "premise: the successor loads warm"
            );
            live(storage, volume);
            let keys = [BYSTANDER, REPLACED, LATE];
            let loaded = keys.map(|n| served(storage, volume, control, &key(n)));
            let ends = (volume.certified()).expect("premise: the successor's load committed");
            assert_eq!(
                ends.as_slice(),
                [(session, lsn)],
                "premise: the successor's load certifies the first tenure's suffix at the late block's LSN, \
                 so the late block stands at that end"
            );
            let (mut possible, start) = follow_on(storage, volume, &records);
            let stored = restart_tests::shard_now(&records).ancestry;
            let certified = Suffix {
                certified: lsn,
                ..own
            };
            assert_eq!(
                stored.as_slice().first(),
                Some(&certified),
                "premise: the store's record certifies the first tenure's suffix at the late block's LSN"
            );
            let successor = volume.authority.session().get();
            successor_fill(storage, (&mut *volume, control), (&media, start));

            // Step 4.
            if lands {
                late.land(&media);
                let landed = range_records(&media.borrow(), session, lsn..lsn + 1);
                assert!(
                    matches!(&landed[..], [Record::Insert(entry), Record::Replace { .. }]
                        if entry.key == key(LATE)),
                    "premise: the landed unit decodes as the first tenure's late block: {landed:?}"
                );
            }

            // Step 5.
            let landed = keys.map(|n| served(storage, volume, control, &key(n)));
            let other = key(OTHER);
            let refilled = fill_beside(storage, volume, control, &other, (&other, &[OTHER; 40]));
            settle(storage, volume, control);
            serve(storage);
            let suffix = [start, start + 1].map(|lsn| {
                let unit = block_unit(lsn) as usize * IO_UNIT;
                whole_block_records(&media.borrow()[unit..unit + IO_UNIT], successor, lsn)
            });
            let own = [SUCCESSORS, OTHER].map(|n| served(storage, volume, control, &key(n)));
            let record = published_pass(storage, (volume, control), (&records, &mut possible));
            let named = record.checkpoint.expect("the record names the pass");
            let checkpoint = checkpoint_entries(storage, &media, (shard(), named));
            LateLast {
                loaded,
                landed,
                suffix,
                refilled,
                own,
                checkpoint: checkpoint.iter().map(|entry| entry.key).collect(),
            }
        },
    )
}

/// A tenure's last suffix block that lands after the next tenure's warm load has ended changes nothing that tenure
/// holds: behind the landing it serves the two objects of its load with their own bytes, the late key misses as it
/// did and the member serves its first publication. Its own suffix goes on: the INSERT of the fill it made ahead of
/// the landing stands on the media, a second fill is acknowledged and its INSERT follows. Its checkpoint goes on:
/// a pass of its four resident objects is written and named. The sibling whose block never lands reads the same.
#[test]
fn a_predecessors_last_block_that_lands_after_its_successors_load_changes_nothing_the_successor_holds()
 {
    for lands in [true, false] {
        let seen = late_last_block(lands);
        let first = |n: u8| Some(bytes(&key(n), &[n; 40]));
        let expected = [first(BYSTANDER), first(REPLACED), None];
        assert_eq!(
            (&seen.loaded, &seen.landed),
            (&expected, &expected),
            "lands {lands}: the successor serves each object of its load with its own bytes, ahead of the \
             landing and behind it, and the late key misses: {seen:?}"
        );
        let own = [(SUCCESSORS, &REFILL), (OTHER, &[OTHER; 40])];
        let inserts = |block: &Option<Vec<Record>>, n: u8| matches!(block.as_deref(), Some([Record::Insert(entry)]) if entry.key == key(n));
        assert!(
            inserts(&seen.suffix[0], SUCCESSORS)
                && inserts(&seen.suffix[1], OTHER)
                && seen.refilled == (Some(LookupError::Missing), Ok(()))
                && seen.own == own.map(|(n, body)| Some(bytes(&key(n), body))),
            "lands {lands}: the successor's own suffix goes on: the block it wrote ahead of the landing stands \
             on the media, its later fill is acknowledged with its INSERT in the next block, and both keys are \
             served: {seen:?}"
        );
        let mut resident = [BYSTANDER, REPLACED, SUCCESSORS, OTHER].map(key).to_vec();
        let mut written = seen.checkpoint.clone();
        resident.sort();
        written.sort();
        assert_eq!(
            written, resident,
            "lands {lands}: the successor's checkpoint goes on: the units of the pass it published hold its \
             four resident objects: {seen:?}"
        );
    }
}

/// What the third tenure of a history of a recorded attempt that lands again showed, in plain values that the
/// tests judge once the fixtures are gone.
#[derive(Debug)]
struct LaterLoad {
    /// How the third tenure's warm load ended, the checkpoint units its report counts failed, and the entries
    /// its pool then holds resident.
    outcome: MetadataOutcome,
    failed_units: u32,
    resident: usize,
    /// The predecessor suffix ends its load raised, each a session and the LSN that session's suffix is certified
    /// to, `None` when the load did not end open.
    raised: Option<Vec<(u64, u64)>>,
    /// What its lookups of the member, of the bystander and of the successor's own key gave, `None` when the load
    /// did not end open.
    member: Option<Looked>,
    bystander: Option<Looked>,
    own: Option<Looked>,
}

/// The third tenure of a history: a fresh host takes the volume over behind the successor, whose commands
/// `reservation` saw, loads warm and looks the member, the bystander and the successor's own key up.
fn later_load(
    records: &Shared,
    media: &super::super::super::device::sim::Media,
    reservation: &std::rc::Rc<std::cell::RefCell<crate::failover::takeover::tests::Reservation>>,
) -> LaterLoad {
    use crate::failover::takeover::tests::{d_host, designate_fresh_host};
    let fresh = designate_fresh_host(records);
    let mut card = Card::new(fresh.pair(), reservation);
    let local = restart_tests::Stored(Ok(fresh));
    takeover(
        records,
        media,
        (d_host(), &mut card, &local),
        |storage, volume, control| {
            load(volume, control);
            let mut seen = LaterLoad {
                outcome: volume.metadata_outcome(),
                failed_units: volume.recovery_report().warm.failed_units,
                resident: resident(storage),
                raised: (volume.certified()).map(|ends| ends.as_slice().to_vec()),
                member: None,
                bystander: None,
                own: None,
            };
            if seen.outcome != MetadataOutcome::Open {
                return seen;
            }
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            let mut looked = |n: u8| {
                let lease = lookup(&mut reader, &key(n), 4);
                Some(lease.map(|lease| {
                    let delivered = read_back(volume, control, &lease);
                    (delivered.status, delivered.bytes)
                }))
            };
            (seen.member, seen.bystander, seen.own) =
                (looked(REPLACED), looked(BYSTANDER), looked(SUCCESSORS));
            seen
        },
    )
}

/// A recorded attempt of a tenure on a block of its suffix lands again over a block the next tenure's own suffix
/// has written since. The first tenure's suffix spans the layout's whole delta region, so the suffix that follows
/// it starts on the unit of the first tenure's block of LSN 0, which lies below the cut of the first tenure's
/// checkpoint and which no replay reads again. The property is CHECK-BEFORE-APPLY of
/// `storage::recovery::delta_replay` with row `block-header` of the corruption classes of `storage::recovery`: a
/// block applies only behind its identity check, and a unit that holds a block of another session and LSN is a
/// hole of the suffix that is read there. By row `suffix-damage` such a hole reads as the suffix's tail where it
/// stands at or above the suffix's certified end with no checked block of the suffix behind it, as it does here;
/// below a certified end it is damage, which the attach refuses.
///
/// 1. A tenure over an open suffix of the region's length turns its device's recording of write attempts on and
///    publishes the member, whose INSERT seals and lands as the block of LSN 0: a recorded attempt, which the
///    history asserts. It publishes the bystander and two more objects, publishes those two again, then a
///    replacement of the member, and a checkpoint of the four through the store double, whose cut lies above every
///    block it wrote.
/// 2. The tenure is lost. The standby takes the volume over, loads warm, records its own suffix, which starts at
///    the first tenure's reserved end, and fills a key of its own. The INSERT lands as the first block of the
///    successor's suffix, on the unit the first tenure's block of LSN 0 held. No store step certifies that block
///    ahead of the successor's loss, which the history asserts on the store's record.
/// 3. With `lands`, the first tenure's recorded attempt lands again on that unit of the shared media.
/// 4. The successor is lost, and a fresh host takes the volume over and loads warm.
///
/// Steps 1 to 3 are premises, which the history asserts as it runs. The returned value is what the third tenure
/// read, beside the successor's session and the first LSN of its suffix.
fn reused_block(lands: bool) -> (LaterLoad, (u64, u64)) {
    use super::sim_tests::{block_unit, range_records, region, whole_block_records};
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let end = region();
    let mut dev = tenure(&storage, &buffers, end);
    dev.control.record_attempts();
    let media = dev.control.shared_media();
    let session = predecessor_session().get();
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end,
    };
    let records = shard_store_with(named(), false, 4, (0, &[own]));

    // Step 1.
    drop(publish(&storage, &mut dev, &key(REPLACED), &[REPLACED; 40]).unwrap());
    settle(&storage, &mut dev.volume, &dev.control);
    let early = (dev.control.attempts().into_iter())
        .find(|attempt| attempt.covers(DELTA))
        .expect("premise: the device recorded the write of the block of LSN 0 as an attempt");
    let held = whole_block_records(&early.bytes, session, 0);
    assert!(
        early.start == DELTA * IO_UNIT as u64
            && matches!(held.as_deref(), Some([Record::Insert(entry)]) if entry.key == key(REPLACED)),
        "premise: the recorded attempt is the one unit of the tenure's block of the member's INSERT: {held:?}"
    );
    // The bystander and two more objects are published while the member's first entry holds its units, so none of
    // them takes those units. The two are then published again: with the blocks of those replacements the cut
    // stands far enough above the block of LSN 0 for the region to hold the successor's first reservation, a step
    // of the least admitted bounds, above it. The member's replacement comes last.
    for n in [BYSTANDER, ENTRY, OTHER, ENTRY, OTHER] {
        drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    drop(publish(&storage, &mut dev, &key(REPLACED), &REPLACEMENT).unwrap());
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
    let published = published_pass(
        &storage,
        (&mut dev.volume, &dev.control),
        (&records, &mut possible),
    );
    assert!(
        published.cut >= SuffixBounds::least_region() && published.ancestry.as_slice() == [own],
        "premise: the record names the tenure's suffix above a cut past the block of LSN 0, with room in the \
         region for the successor's first reservation under admitted bounds: {published:?}"
    );

    // Step 2.
    drop(dev);
    let reservation = a_holds_c_registered();
    let mut card = Card::new(c_pair(), &reservation);
    let successor = takeover(
        &records,
        &media,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Open,
                "premise: the successor loads warm"
            );
            live(storage, volume);
            assert_eq!(
                [REPLACED, BYSTANDER].map(|n| served(storage, volume, control, &key(n))),
                [
                    Some(bytes(&key(REPLACED), &REPLACEMENT)),
                    Some(bytes(&key(BYSTANDER), &[BYSTANDER; 40]))
                ],
                "premise: the successor holds the member's replacement and the bystander"
            );
            let (_, start) = follow_on(storage, volume, &records);
            assert_eq!(
                (start, u64::from(block_unit(start))),
                (end, DELTA),
                "premise: the successor's suffix starts on the unit of the first tenure's block of LSN 0"
            );
            successor_fill(storage, (&mut *volume, control), (&media, start));
            let chain = restart_tests::shard_now(&records).ancestry;
            assert!(
                matches!(chain.as_slice().last(), Some(last) if last.start == start && last.certified == start),
                "premise: the successor is lost before a store step certifies its block, so the block stands \
                 at its suffix's certified end: {chain:?}"
            );

            // Step 3.
            if lands {
                early.land(&media);
                let landed = range_records(&media.borrow(), session, 0..1);
                assert!(
                    matches!(&landed[..], [Record::Insert(entry)] if entry.key == key(REPLACED)),
                    "premise: the landed unit decodes as the first tenure's block of LSN 0: {landed:?}"
                );
            }
            (volume.authority.session().get(), start)
        },
    );

    // Step 4.
    (later_load(&records, &media, &reservation), successor)
}

/// A recorded attempt of an earlier tenure on a block of its suffix that lands over a block the next tenure's own
/// suffix has written since gives a later load no record of the earlier tenure: the third tenure's load is
/// installable, the member serves its replacement, which the first tenure's checkpoint holds, and never the bytes
/// of the first publication the landed block's INSERT names, and the bystander serves its own bytes. The landed
/// unit is no block of the successor's suffix and stands at that suffix's certified end, so the load reads the
/// suffix as ending there and the successor's own key misses. The sibling with no landing restores the successor's
/// key from its block.
#[test]
fn an_earlier_tenures_block_that_lands_over_a_block_of_the_next_tenures_suffix_is_not_applied_by_a_later_load()
 {
    for lands in [true, false] {
        let (seen, (successor, start)) = reused_block(lands);
        assert_eq!(
            (seen.outcome, seen.failed_units, &seen.bystander),
            (MetadataOutcome::Open, 0, &complete(BYSTANDER)),
            "lands {lands}: the third tenure's load is installable, every unit of its checkpoint checks and the \
             bystander serves its own bytes: {seen:?}"
        );
        assert_eq!(
            seen.member,
            Some(Ok((
                ReadStatus::Complete,
                bytes(&key(REPLACED), &REPLACEMENT)
            ))),
            "lands {lands}: the third tenure applies no INSERT of the first tenure's block, so the member \
             serves its replacement: {seen:?}"
        );
        let (resident, own) = match lands {
            true => (4, Some(Err(LookupError::Missing))),
            false => (
                5,
                Some(Ok((ReadStatus::Complete, bytes(&key(SUCCESSORS), &REFILL)))),
            ),
        };
        assert_eq!(
            (seen.resident, &seen.own),
            (resident, &own),
            "lands {lands}: the third tenure holds the four objects of the checkpoint and, from the successor's \
             block alone, the successor's key: {seen:?}"
        );
        let raised = match lands {
            true => Vec::new(),
            false => vec![(successor, start + 1)],
        };
        assert_eq!(
            seen.raised,
            Some(raised),
            "lands {lands}: the third tenure's load certifies the successor's suffix to its first hole: the \
             landed unit leaves that end where it stood, and the successor's own block raises it past that \
             block: {seen:?}"
        );
    }
}

/// A recorded attempt of a tenure on a unit of one of its checkpoints lands again over a unit the next tenure's
/// own checkpoint has written since. The property is rows `header-identity` and `unit-header` of the corruption
/// classes of `storage::recovery`: a unit of another capture and session adds no row and is listed as failed, and
/// the attach refuses `Unloadable(StaleWrite)` when the failed data units left no whole entry of the slot.
///
/// 1. A tenure over an open suffix turns its device's recording of write attempts on, publishes the bystander and
///    the member, and publishes a first checkpoint of both through the store double. The device recorded the write
///    of that checkpoint's data unit as an attempt, whose bytes are the unit the media hold and whose slot decodes
///    to both rows, which the history asserts.
/// 2. The tenure publishes a replacement of the member and a second checkpoint, which takes another slot and which
///    the record then names. No checkpoint the record names from here on holds the member's first entry.
/// 3. The tenure is lost. The standby takes the volume over, loads warm, records its own suffix and publishes
///    checkpoints of its resident set until one takes the slot of the first tenure's first checkpoint: its data
///    unit is written over the unit the recorded attempt names.
/// 4. With `lands`, the first tenure's recorded attempt lands again on that unit of the shared media.
/// 5. The successor is lost, and a fresh host takes the volume over and loads warm.
///
/// Steps 1 to 4 are premises, which the history asserts as it runs. The returned value is what the third tenure
/// read.
fn reused_checkpoint_unit(lands: bool) -> LaterLoad {
    use super::sim_tests::checkpoint_entries;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    dev.control.record_attempts();
    let media = dev.control.shared_media();
    let session = predecessor_session().get();
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let records = shard_store_with(named(), false, 4, (0, &[own]));
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));

    // Step 1.
    for n in [BYSTANDER, REPLACED] {
        drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    let earlier = published_pass(
        &storage,
        (&mut dev.volume, &dev.control),
        (&records, &mut possible),
    );
    let earlier = earlier.checkpoint.expect("the record names the pass");
    let unit = (layout().prefix_unit(earlier.slot, 1)).expect("a data unit of the slot");
    let at = unit as usize * IO_UNIT;
    let stale = (dev.control.attempts().into_iter())
        .rfind(|attempt| attempt.covers(unit))
        .expect(
            "premise: the device recorded the write of the checkpoint's data unit as an attempt",
        );
    assert_eq!(
        (stale.start, stale.bytes.len(), earlier.units),
        (at as u64, IO_UNIT, 2),
        "premise: the recorded attempt is the one data unit of the first checkpoint"
    );
    let mut rows: Vec<[u8; 32]> = (checkpoint_entries(&storage, &media, (shard(), earlier)).iter())
        .map(|entry| entry.key)
        .collect();
    rows.sort();
    assert!(
        media.borrow()[at..at + IO_UNIT] == stale.bytes[..],
        "premise: the attempt's bytes are the data unit the media hold for the first checkpoint"
    );
    assert_eq!(
        rows,
        [key(BYSTANDER), key(REPLACED)],
        "premise: the first checkpoint's slot decodes to both rows"
    );

    // Step 2.
    drop(publish(&storage, &mut dev, &key(REPLACED), &REPLACEMENT).unwrap());
    let later = published_pass(
        &storage,
        (&mut dev.volume, &dev.control),
        (&records, &mut possible),
    );
    let later = later.checkpoint.expect("the record names the pass");
    assert_ne!(
        later.slot, earlier.slot,
        "premise: the second checkpoint takes another slot"
    );

    // Step 3.
    drop(dev);
    let reservation = a_holds_c_registered();
    let mut card = Card::new(c_pair(), &reservation);
    takeover(
        &records,
        &media,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Open,
                "premise: the successor loads warm"
            );
            live(storage, volume);
            assert_eq!(
                [REPLACED, BYSTANDER].map(|n| served(storage, volume, control, &key(n))),
                [
                    Some(bytes(&key(REPLACED), &REPLACEMENT)),
                    Some(bytes(&key(BYSTANDER), &[BYSTANDER; 40]))
                ],
                "premise: the successor holds the member's replacement and the bystander, and never held \
                 the member's first entry"
            );
            let (mut possible, _) = follow_on(storage, volume, &records);
            let own = (0..3).find_map(|_| {
                let record =
                    published_pass(storage, (&mut *volume, control), (&records, &mut possible));
                record.checkpoint.filter(|named| named.slot == earlier.slot)
            });
            assert!(
                matches!(own, Some(named) if named.units == 2),
                "premise: the record names a checkpoint of the successor in the slot of the first tenure's \
                 first checkpoint: {own:?}"
            );
            assert_ne!(
                media.borrow()[at..at + IO_UNIT],
                stale.bytes[..],
                "premise: the successor's checkpoint wrote the unit the recorded attempt names"
            );

            // Step 4.
            if lands {
                stale.land(&media);
            }
        },
    );

    // Step 5.
    later_load(&records, &media, &reservation)
}

/// A recorded attempt of an earlier tenure on a checkpoint unit that lands over a unit the next tenure's own
/// checkpoint has written since gives a later load no row: the third tenure's load counts the landed unit failed
/// and, since that unit held every row of the slot, refuses the slot whole as a stale write and holds no entry
/// resident, so the member's first entry, which the landed unit names and the successor never held, is not live.
/// The sibling with no landing restores both objects of the successor's checkpoint and serves their bytes.
#[test]
fn an_earlier_tenures_checkpoint_unit_that_lands_over_a_unit_of_the_next_tenures_checkpoint_gives_a_later_load_no_row()
 {
    use super::super::super::recovery::LoadRefusal;
    for lands in [true, false] {
        let seen = reused_checkpoint_unit(lands);
        let (outcome, resident) = match lands {
            true => (MetadataOutcome::Unloadable(LoadRefusal::StaleWrite), 0),
            false => (MetadataOutcome::Open, 2),
        };
        assert_eq!(
            (seen.outcome, seen.failed_units, seen.resident),
            (outcome, u32::from(lands), resident),
            "lands {lands}: the third tenure's load refuses the landed unit and, with it, the slot, and takes \
             no row of it, so no entry the successor never held is live: {seen:?}"
        );
        let served =
            |n: u8, body: &[u8]| (!lands).then(|| Ok((ReadStatus::Complete, bytes(&key(n), body))));
        assert_eq!(
            (&seen.member, &seen.bystander),
            (
                &served(REPLACED, &REPLACEMENT),
                &served(BYSTANDER, &[BYSTANDER; 40])
            ),
            "lands {lands}: with no landing the third tenure serves both objects of the successor's \
             checkpoint, and behind the refusal it looks none up: {seen:?}"
        );
    }
}

/// The waiting set: a retired slot that no right holds and that waits only for its unwritten block is visited once
/// and then left unvisited while the durable prefix stands; a slot a lease holds is visited by every call, a new
/// retirement is the only slot the next call visits, every call still reports each waiting slot, and once the block
/// persists one pass visits and returns them all.
#[test]
fn a_retired_slot_waiting_for_its_block_is_visited_once_until_the_prefix_moves() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    for n in 1..=3 {
        drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let free = units(&storage).0;
    let slots = storage.pool().records().len();
    let invalidate = |n: u8| {
        let ended = storage.invalidate(&key(n), 4, &mut WorkBudget::new(1 << 20));
        assert!(ended.unwrap().removed.is_some());
    };
    let service = || storage.service(&mut WorkBudget::new(1 << 10)).unwrap();
    // The REMOVE records wait in the open block, which no tick has sealed. A lease holds key 1's retired slot by a
    // right, so every call visits that slot; key 2's slot waits for the block alone and is visited once.
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(1), 4).unwrap();
    invalidate(1);
    invalidate(2);
    serve(&storage);
    for _ in 0..2 {
        let walked = service();
        assert_eq!((walked.visited, walked.held), (1, 1), "{walked:?}");
        assert_eq!(walked.awaiting_journal, 1);
    }
    // With the lease gone key 1's slot waits for the block too, and after the visit that finds it no call visits
    // either slot.
    drop(lease);
    serve(&storage);
    for _ in 0..3 {
        let idle = service();
        assert_eq!((idle.visited, idle.awaiting_journal), (0, 2), "{idle:?}");
        assert!(idle.pending && !idle.budget_exhausted);
        assert_eq!((idle.covered, idle.park_covered), (slots, slots));
    }
    assert_eq!(units(&storage).0, free, "no waiting slot returned");

    // A third retirement is the one slot the next calls visit, until it waits for the block as well.
    invalidate(3);
    let walked = service();
    assert_eq!((walked.visited, walked.serviced), (1, 0), "{walked:?}");
    // On the slot's final visit, `service` counts it as the third slot in `awaiting_journal` because only the
    // durable prefix still blocks reuse.
    let mut calls = vec![(walked.visited, walked.awaiting_journal)];
    for _ in 0..8 {
        let _ = storage.certify(&mut WorkBudget::new(1 << 10)).unwrap();
        let pass = service();
        calls.push((pass.visited, pass.awaiting_journal));
    }
    let last = calls
        .iter()
        .rposition(|&(visited, _)| visited == 1)
        .unwrap();
    assert_eq!(calls[last], (1, 3), "{calls:?}");
    assert!(
        calls[last + 1..].iter().all(|&call| call == (0, 3)),
        "{calls:?}"
    );
    serve(&storage);
    let idle = service();
    assert_eq!((idle.visited, idle.awaiting_journal), (0, 3));

    // The block persists and the prefix moves: the next pass visits the three slots and returns them.
    settle(&storage, &mut dev.volume, &dev.control);
    let returned = service();
    assert_eq!(
        (
            returned.visited,
            returned.serviced,
            returned.awaiting_journal
        ),
        (3, 3, 0),
        "{returned:?}"
    );
    assert!(units(&storage).0 > free);
    assert!(!service().pending, "nothing is left to return");
}

/// A step that certifies raises the reserved end in the same write, `step` blocks past the head of its sample, where
/// four steps and four margins, 20 blocks, lie between that head and the capacity of 22. A step with nothing to certify,
/// and one nearer to the capacity, leave the reserved end until the head lies within `margin` blocks of it.
///
/// The steps run twice: once as each is sampled, and once `late`, where the log takes the next row's blocks between a
/// step's sample and its run, as beside a slow store. The ends are those of the sample.
///
/// Five wrong forms fail. One raises the end in a step that certifies nothing: the record behind the first then holds 5.
/// One raises it within the margin alone: behind the second step it stands at the 4 blocks of the open, for 6. One counts
/// the blocks from the durable end, for 5. One leaves less room, four steps alone: the record behind the third then
/// holds 7. One reads the room at the head of the run: behind the second step that ran late it stands at 4.
#[test]
fn a_step_that_certifies_raises_the_reserved_end_in_the_same_write_and_one_with_nothing_to_certify_does_not()
 {
    for late in [false, true] {
        steps_by_row(late);
    }
}

fn steps_by_row(late: bool) {
    let storage = atomic(storage(1));
    let (records, mut possible) = named_store();
    let mut host = client(&records);
    let record = super::super::super::store::Key::Shard(shard());
    let read = host.read::<ShardRecord>(record).unwrap();
    let own = Own::of(read.value());
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 4,
        margin: 1,
    };
    let (mut read, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        (&storage, &[]),
        bounds,
    )
    .0
    .unwrap();
    assert!(opened);
    let remove = Record::Remove {
        identity: super::super::super::recovery::delta::Identity {
            key: key(1),
            allocation: 1,
            session: predecessor_session().get(),
            version: 1,
        },
        cause: Cause::Evict,
    };
    let commits = || records.0.borrow().commit_count(&record);
    // Appends blocks, lands the writes of the oldest and reads the head and the durable end.
    let moved = |(appends, lands): (u64, u64)| {
        storage
            .with_suffix(|log| {
                for _ in 0..appends {
                    log.append(1, &remove).expect("a block below both ends");
                    log.seal_cut();
                }
                for _ in 0..lands {
                    let (lsn, _) = take(log).expect("a sealed block");
                    log.written(lsn);
                }
                (log.head(), log.durable())
            })
            .unwrap()
    };
    // Each row names the blocks that the log appends and lands ahead of the step, the head and the durable end that the
    // step samples, the certified and the reserved end that it leaves, and its commits.
    let rows = [
        ((1, 0), (1, 0), (0, 4), 0),
        ((1, 1), (2, 1), (1, 6), 1),
        ((1, 1), (3, 2), (2, 6), 1),
        ((2, 3), (5, 5), (5, 9), 1),
    ];
    let mut sampled = moved(rows[0].0);
    for (row, (_, sample, ends, commit)) in rows.into_iter().enumerate() {
        assert_eq!(sampled, sample, "premise: late {late}, row {row}");
        let next = rows.get(row + 1).map(|next| next.0);
        if late {
            SUBMITTED.set(Some(sampled));
            sampled = next.map_or(sampled, moved);
        }
        let before = commits();
        let stepped = suffix_step_under_refused_bounds(
            &mut host,
            &mut possible,
            (read, own),
            &storage,
            bounds,
        );
        read = stepped.0.expect("the store takes the step");
        let kept = read.value().ancestry.as_slice()[0];
        let row = format!("late {late}, row {row}");
        assert_eq!((kept.certified, kept.end), ends, "{row}");
        assert_eq!(commits() - before, commit, "{row}: the step's writes");
        let log = storage.with_suffix(|log| log.recorded()).unwrap();
        assert_eq!((log.certified, log.end), ends, "{row}: the log's ends");
        if !late {
            sampled = next.map_or(sampled, moved);
        }
    }
}

/// The store step clamps every extension to the log's capacity, so the store never refuses one; the
/// durable prefix is certified whatever the extension does, and the handoff signal rises once the head nears
/// `start + J`.
#[test]
fn suffix_step_clamps_its_extension_to_the_capacity_and_certifies_up_to_the_handoff() {
    let storage = atomic(storage(1));
    let (records, mut possible) = named_store();
    let mut host = client(&records);
    let record = super::super::super::store::Key::Shard(shard());
    let read = host.read::<ShardRecord>(record).unwrap();
    let own = Own::of(read.value());
    let session = predecessor_session().get();
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 5,
        margin: 2,
    };
    let (mut read, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        (&storage, &[]),
        bounds,
    )
    .0
    .unwrap();
    assert!(opened);
    let identity = super::super::super::recovery::delta::Identity {
        key: key(1),
        allocation: 1,
        session,
        version: 1,
    };
    let remove = Record::Remove {
        identity,
        cause: Cause::Evict,
    };
    let mut due = SuffixDue::default();
    for _ in 0..64 {
        // One block per round, written at once, so the durable prefix follows the head.
        let appended = storage
            .with_suffix(|log| {
                let appended = log.append(1, &remove).is_ok();
                log.seal_cut();
                if let Some((lsn, _)) = take(log) {
                    log.written(lsn);
                }
                appended
            })
            .unwrap();
        let stepped = suffix_step_under_refused_bounds(
            &mut host,
            &mut possible,
            (read, own),
            &storage,
            bounds,
        );
        read = stepped.0.expect("the store admits every clamped extension");
        due = stepped.1.expect("the step sampled the log");
        if !appended && due.handoff {
            break;
        }
    }
    let ancestry = read.value().ancestry.as_slice();
    let capacity = storage.with_suffix(|log| log.capacity()).unwrap();
    assert_eq!(capacity, 22, "J of the layout from start 0 and floor 0");
    assert_eq!(
        ancestry[0].end, capacity,
        "the reserved end stops at the capacity"
    );
    assert_eq!(
        ancestry[0].certified,
        storage.with_suffix(|log| log.durable()).unwrap(),
        "the durable prefix is certified"
    );
    assert!(due.handoff, "the head nears start + J");
    assert!(
        !due.publication,
        "the capacity is the tenure's bound, which a publish does not raise"
    );
}

/// A block whose writes keep failing ends the metadata `MetadataFailed` once its failures pass
/// `metadata_retries`, which closes admission, rather than resubmitting it on every turn; an earlier block's failure
/// followed by its persistence leaves the next block its whole retry budget.
#[test]
fn a_delta_block_that_keeps_failing_ends_the_metadata_after_its_retries() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    // The INSERT's block fails once and persists on its resend, which resets the failure count.
    fail_first_write(&mut dev, 0);
    settle(&storage, &mut dev.volume, &dev.control);
    let lsn = storage.with_suffix(|log| log.head()).unwrap();
    let mut budget = WorkBudget::new(1 << 20);
    assert!(
        storage
            .invalidate(&key(1), 4, &mut budget)
            .unwrap()
            .removed
            .is_some()
    );
    let retries = dev.volume.metadata.retries;
    // Every write of the REMOVE's block is faulted while pending.
    let faulted = fault_block_writes(&mut dev, lsn, usize::MAX);
    assert_eq!(
        faulted,
        retries as usize + 1,
        "one attempt and its retries, each failed"
    );
    assert_eq!(
        dev.volume.metadata_outcome(),
        MetadataOutcome::MetadataFailed
    );
    assert!(storage.is_closed(), "the failed suffix closes admission");
}

/// At the largest `metadata_retries` a block that has failed all but one of the times its retries allow is written
/// again after its next failure. Where that write persists, the durable prefix passes the block and the metadata
/// stays `Open` with admission open. Where it fails, that failure is the first past the retries and ends the
/// metadata `MetadataFailed`, which closes admission.
#[test]
fn a_delta_block_at_the_largest_retry_count_takes_its_last_retry_and_ends_on_the_failure_past_it() {
    for (fail, outcome, durable) in [
        (1, MetadataOutcome::Open, 1),
        (2, MetadataOutcome::MetadataFailed, 0),
    ] {
        let storage = storage(1);
        let buffers = arena_with(4, 9);
        let mut dev = tenure(&storage, &buffers, 16);
        dev.volume.metadata.retries = u32::MAX;
        dev.volume.metadata.delta_retry.1 = (u32::MAX - 1).into();
        drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
        // The INSERT's block is the block of LSN 0.
        let written = fault_block_writes(&mut dev, 0, fail);
        let durable_at = storage.with_suffix(|log| log.durable()).unwrap();
        assert_eq!(
            (
                written,
                dev.volume.metadata_outcome(),
                storage.is_closed(),
                durable_at
            ),
            (2, outcome, outcome != MetadataOutcome::Open, durable),
            "{fail} failed writes of the block"
        );
    }
}

/// After a panic poisons the capture mutex the log closes, its sealed blocks drain to their units and the tick
/// publishes their prefix, the closed log stays required, so a fill and a removal refuse `History`, and a
/// checkpoint-unit command is admitted once no sealed block waits; the priority check takes no mutex.
#[test]
fn a_poisoned_capture_drains_its_blocks_and_then_admits_checkpoint_units() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    storage.start_capture(1024, true, 1024).unwrap();
    let sealed = storage.with_suffix(|log| log.head()).unwrap();
    assert!(sealed > 0, "the capture start sealed the insert's block");
    let entries = drain(&storage);
    let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = storage.pool().capture_lock().unwrap();
        panic!("a panic under the capture mutex");
    }));
    assert!(poisoned.is_err());
    settle_poisoned(&storage, &mut dev);
    assert_eq!(
        delta_units(&dev.control),
        (0..sealed).map(|lsn| DELTA + lsn).collect::<Vec<_>>(),
        "every sealed block landed at its unit"
    );
    assert_eq!(
        (dev.volume.journal_words.prefix).load(std::sync::atomic::Ordering::Acquire),
        sealed,
        "the tick published the drained prefix"
    );
    // The closed log stays required: a fill and a removal refuse `History` and change nothing.
    refused(&storage, &mut dev, SuffixShort::Room);
    let session = predecessor_session().get();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), None);
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: 9,
    };
    let mut stage = StagedCheckpoint::new(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        &mut possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    assert_eq!(
        dev.volume.stage_unit_write(&possible, &mut stage, 0),
        Ok(())
    );
}

/// The drain tests the log ahead of its cleanup of a poisoned capture mutex, which closes the log. Over a poisoned
/// mutex each refused log keeps its admission, its record, its place and its requirement, and the metadata ends
/// `MetadataFailed` with no block written: a log of a later session of the shard, a log of the volume's own pair
/// opened over another layout than the attach bound, and a log of the volume's own pair whose pair is dropped
/// behind its record, a state no production path builds. The open block of each holds one record. The control
/// runs the volume's own log over the same poisoned mutex: the cleanup closes it and drops its open block, and the
/// metadata stays open.
#[test]
fn a_poisoned_capture_leaves_a_log_the_drain_refuses_as_the_drain_found_it() {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Log {
        Own,
        LaterSession,
        OtherLayout,
        NoPair,
    }
    let own = predecessor_session().get();
    let later = super::super::super::recovery::session_at(3, 4).get();
    let narrow = Layout {
        slot_units: 2,
        entries: crate::failover::records::UNIT_ENTRIES as u32,
        ..layout()
    };
    assert_eq!(
        (narrow.check_floor(), narrow.units, narrow == layout()),
        (Ok(()), layout().units, false),
        "premise: another layout over the same metadata units that passes its floor"
    );
    for row in [Log::LaterSession, Log::OtherLayout, Log::NoPair, Log::Own] {
        let arm = format!("the log of {row:?}");
        let session = if row == Log::LaterSession { later } else { own };
        let over = if row == Log::OtherLayout {
            narrow
        } else {
            layout()
        };
        let storage = storage(1);
        let buffers = arena_with(4, 9);
        let mut dev = cold(&storage, &buffers);
        let suffix = Suffix {
            session,
            start: 0,
            certified: 0,
            end: 16,
        };
        let open = (SUFFIX_LIMITS, &over);
        let opened =
            storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), open, suffix, 0));
        assert_eq!(opened, Ok(true), "{arm}: premise: the log opens");
        drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
        if row == Log::NoPair {
            storage.with_suffix(SuffixLog::drop_pair).unwrap();
        }
        // The log's state as the raw try of the mutex reads it, which a poisoned mutex still yields.
        let read = |storage: &Storage<TestPlatform>| {
            let found = (storage.pool().capture_membership_lock())
                .expect("premise: no other holder has the mutex");
            let log = &found.suffix;
            let held = (log.is_open(), log.queued(), log.head(), log.required());
            (found.poisoned(), (log.tenure(), log.layout()), held)
        };
        let before = read(&storage);
        let pair = (row != Log::NoPair).then_some((shard(), session));
        assert!(
            !before.0 && before.1 == (pair, Some(over)),
            "{arm}: premise: a free mutex, the log's pair and its layout, {before:?}"
        );
        let (open, (blocks, bytes), head, required) = before.2;
        assert!(
            open && blocks == 1 && bytes > 0 && head == 0 && required,
            "{arm}: premise: an open, required log whose open block holds the fill's record, {before:?}"
        );
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = storage.pool().capture_lock().unwrap();
            panic!("a panic under the capture mutex");
        }));
        assert!(poisoned.is_err());
        dev.control.clear_capture();
        let writes = dev.control.accepted(Operation::Write);
        for _ in 0..16 {
            tick(&mut dev.volume, &dev.control);
        }
        let after = read(&storage);
        if row == Log::Own {
            assert_eq!(
                after,
                (true, before.1, (false, (0, 0), 0, true)),
                "{arm}: the control: the cleanup closes the volume's own log and drops its open block"
            );
            assert_eq!(
                dev.volume.metadata_outcome(),
                MetadataOutcome::Open,
                "{arm}"
            );
            continue;
        }
        assert_eq!(
            after,
            (true, before.1, before.2),
            "{arm}: the log keeps its admission, its record, its head and its requirement"
        );
        assert_eq!(
            dev.volume.metadata_outcome(),
            MetadataOutcome::MetadataFailed,
            "{arm}"
        );
        assert!(
            !dev.control.capture().overflow,
            "{arm}: complete device capture"
        );
        assert!(
            submitted(&dev.control, Operation::Write).is_empty(),
            "{arm}: no write was submitted"
        );
        assert_eq!(
            dev.control.accepted(Operation::Write),
            writes,
            "{arm}: no new accepted write"
        );
        assert!(storage.is_closed(), "{arm}: admission closes");
    }
}

/// Ticks a volume whose capture mutex is poisoned until its sealed blocks drained.
fn settle_poisoned(storage: &Storage<TestPlatform>, dev: &mut Device<'_, '_>) {
    for _ in 0..64 {
        tick(&mut dev.volume, &dev.control);
        let idle = storage
            .pool()
            .suffix_due
            .load(std::sync::atomic::Ordering::Relaxed)
            == u64::MAX;
        if idle
            && dev.volume.metadata.delta.is_none()
            && dev.volume.metadata.commands[JOURNAL].is_none()
        {
            return;
        }
    }
    panic!("the poisoned log drains");
}

/// The storage's suffix backlog reads the tenure's log under one try of the capture mutex. A log that never opened
/// reads none; an open idle log reads its queue bound and an age of 0 with no clock sample; an open block ages from
/// its first record to a sample taken under the guard, which a try of the mutex inside that sample finds held; a
/// held mutex reads none with no clock sample and raises nothing of the pool's count of lost tries, and a poisoned
/// one reads none; closing the storage's admission leaves an open log reporting, and closing the log's own
/// admission reads none.
#[test]
fn the_storage_suffix_backlog_reads_an_open_log_under_one_try_of_the_capture_mutex() {
    use std::cell::Cell;
    use std::rc::Rc;
    let backlog = |blocks, age_ns| {
        Some(SuffixBacklog {
            blocks,
            limit: SUFFIX_LIMITS.queue_blocks as u64,
            age_ns,
        })
    };
    let unopened = storage(1);
    let unopened_buffers = arena_with(4, 9);
    let _cold = cold(&unopened, &unopened_buffers);
    assert_eq!(unopened.suffix_backlog(), None, "a log that never opened");
    let ended = storage(1);
    let ended_buffers = arena_with(4, 9);
    let _ended = tenure(&ended, &ended_buffers, 16);
    assert_eq!(ended.suffix_backlog(), backlog(0, Some(0)));
    ended.with_suffix(SuffixLog::close).unwrap();
    assert_eq!(ended.suffix_backlog(), None, "the log's admission closed");

    let storage = Rc::new(storage(1));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let taken = storage.platform.samples_taken();
    assert_eq!(storage.suffix_backlog(), backlog(0, Some(0)), "an idle log");
    assert_eq!(
        storage.platform.samples_taken(),
        taken,
        "an idle log takes no clock sample"
    );
    storage.platform.ticks(&[Some(10)]);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    storage.platform.ticks(&[Some(25)]);
    // The hook runs inside the read's clock sample and records what a try of the capture mutex finds there. The
    // test asserts the record after the read: a panic inside the sample would unwind through the read's guard and
    // poison the mutex the later lines read.
    let sampled = Rc::new(Cell::new(None));
    let (inside, seen) = (Rc::clone(&storage), Rc::clone(&sampled));
    IN_SAMPLE.with(|hook| {
        hook.set(Some(Box::new(move || {
            let held = matches!(inside.pool().capture_lock(), Err(GateError::Contended));
            seen.set(Some(held));
        })));
    });
    assert_eq!(
        storage.suffix_backlog(),
        backlog(1, Some(15)),
        "the open block ages from its first record"
    );
    assert_eq!(
        sampled.get(),
        Some(true),
        "the read samples the clock while it holds the capture mutex"
    );
    let taken = storage.platform.samples_taken();
    let guard = storage.pool().capture_lock().unwrap();
    assert_eq!(storage.suffix_backlog(), None, "a held mutex");
    drop(guard);
    assert_eq!(
        storage.capture_lost(),
        0,
        "the read is the host report's own: its lost try raises nothing of the pool's count"
    );
    assert_eq!(
        storage.platform.samples_taken(),
        taken,
        "a held mutex takes no clock sample"
    );
    storage.close();
    assert!(storage.is_closed());
    assert_eq!(
        storage.suffix_backlog(),
        backlog(1, Some(15)),
        "closing the storage's admission leaves the open log reporting"
    );
    let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = storage.pool().capture_lock().unwrap();
        panic!("a panic under the capture mutex");
    }));
    assert!(poisoned.is_err());
    assert_eq!(storage.suffix_backlog(), None, "a poisoned mutex");
}

/// A suffix the tenure required before it opened refuses every fill and removal `History`, changing nothing, and
/// an open with invalid limits keeps it required; once it opens, both are recorded.
#[test]
fn a_required_suffix_refuses_every_change_until_it_opens() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    storage.require_suffix().unwrap();
    refused(&storage, &mut dev, SuffixShort::Unopened);
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end: 16,
    };
    let open = |limits: SuffixLimits| {
        let open = (limits, &layout());
        (storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), open, own, 0))).unwrap()
    };
    let invalid = SuffixLimits {
        uncertified: 0,
        ..SUFFIX_LIMITS
    };
    assert!(!open(invalid));
    refused(&storage, &mut dev, SuffixShort::Unopened);
    assert!(open(SUFFIX_LIMITS));
    drop(publish(&storage, &mut dev, &key(2), &[2; 40]).unwrap());
    let mut budget = WorkBudget::new(1 << 20);
    assert!(
        storage
            .invalidate(&key(1), 4, &mut budget)
            .unwrap()
            .removed
            .is_some()
    );
    settle(&storage, &mut dev.volume, &dev.control);
    let records: Vec<Record> = (0..storage.with_suffix(|log| log.durable()).unwrap())
        .flat_map(|lsn| block_records(&dev.control, lsn))
        .collect();
    assert!(
        matches!(records[..], [Record::Insert(ref insert), Record::Remove { identity, .. }]
            if insert.key == key(2) && identity.key == key(1)),
        "{records:?}"
    );
}

/// A copy of the candidate's extents that finds no memory is no state of the log. The tenure requires a log that
/// never opened, and the publication's interposition ahead of its capture hold arms the allocator's one refusal:
/// behind it the publication asks the allocator for nothing ahead of the room of that copy, so the refusal meets
/// the copy's reservation, which the case reads from the count of fired refusals. The fill is refused
/// `History(Room)`, the refusal a PUT answers with `ObjectPressure`, and not by the log's state: the same fill
/// with memory, behind it, is refused `Unopened` by the log, whose open would clear that refusal and would supply
/// no memory. A refusal that read the log's state at the failed copy would give `Unopened` for the first fill.
/// The refusing allocator stands in a test build with debug assertions on, and so does the case.
#[cfg(debug_assertions)]
#[test]
fn a_fill_whose_entry_finds_no_memory_is_refused_as_room_under_a_required_log_that_never_opened() {
    use super::super::super::publication::INTERPOSE_BEFORE_INHIBITION;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    storage.require_suffix().unwrap();
    let fired = crate::instrument::refusals();
    INTERPOSE_BEFORE_INHIBITION.with(|hook| hook.set(Some(|_| crate::instrument::refuse_next())));
    let roomless = publish(&storage, &mut dev, &key(2), &[2; 40]).err();
    assert_eq!(
        crate::instrument::refusals() - fired,
        1,
        "premise: the copy's reservation met the one refusal"
    );
    assert_eq!(
        roomless,
        Some(FillPublishError::History(SuffixShort::Room)),
        "memory is no state of the log"
    );
    assert_eq!(
        publish(&storage, &mut dev, &key(2), &[2; 40]).err(),
        Some(FillPublishError::History(SuffixShort::Unopened)),
        "with memory the log refuses the same fill by its state"
    );
}

/// A fill and a removal of `key(1)`'s entry each refuse `History` and change no membership word or log state, and
/// the entry still serves. The fill's refusal carries `short`, how the log the caller built stands: `Unopened` for
/// a required log that never opened and `Room` for one closed behind its open.
fn refused<'s>(storage: &'s Storage<TestPlatform>, dev: &mut Device<'s, '_>, short: SuffixShort) {
    let pool = storage.pool();
    let words = || {
        (
            pool.insert_step.load(std::sync::atomic::Ordering::Relaxed),
            pool.eligible.load(std::sync::atomic::Ordering::Relaxed),
            pool.suffix_tail.load(std::sync::atomic::Ordering::Relaxed),
            storage.with_suffix(|log| (log.head(), log.idle(), log.required())),
        )
    };
    let before = words();
    assert_eq!(
        publish(storage, dev, &key(2), &[2; 40]).err(),
        Some(FillPublishError::History(short))
    );
    let mut budget = WorkBudget::new(1 << 20);
    assert_eq!(
        storage.invalidate(&key(1), 4, &mut budget).err(),
        Some(super::super::super::InvalidateError::History)
    );
    assert_eq!(words(), before, "the refused changes changed nothing");
    assert_eq!(
        served(storage, &mut dev.volume, &dev.control, &key(1)),
        Some(bytes(&key(1), &[1; 40]))
    );
}

/// A Publish whose cut reached the reserved end drops the tenure's suffix from the record; the next store step
/// records a continuation from the cut, certifies and extends it, and the log admits again.
#[test]
fn a_publish_at_the_reserved_end_is_followed_by_a_continuation_of_the_suffix() {
    use super::super::super::checkpoint::tests::published_over;
    let storage = atomic(storage(1));
    let (records, mut possible) = named_store();
    let mut host = client(&records);
    let record = super::super::super::store::Key::Shard(shard());
    let read = host.read::<ShardRecord>(record).unwrap();
    let own = Own::of(read.value());
    let session = predecessor_session().get();
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 2,
        margin: 1,
    };
    let (read, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        (&storage, &[]),
        bounds,
    )
    .0
    .unwrap();
    assert!(opened);
    let remove = |n: u8| Record::Remove {
        identity: super::super::super::recovery::delta::Identity {
            key: super::super::super::publish_tests::key(n),
            allocation: 1,
            session,
            version: 1,
        },
        cause: Cause::Evict,
    };
    let append = |n: u8| {
        storage
            .with_suffix(|log| {
                let appended = log.append(1, &remove(n));
                log.seal_cut();
                if let Some((lsn, _)) = take(log) {
                    log.written(lsn);
                }
                appended.map(|_| ())
            })
            .unwrap()
    };
    assert_eq!((append(1), append(2)), (Ok(()), Ok(())));
    assert_eq!(
        append(3),
        Err(super::super::super::recovery::suffix::SuffixRefusal::Reserved)
    );
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(&storage);
    let proof = storage.cut_intact((shard(), session), counter).unwrap();
    assert_eq!(
        proof.cut(),
        2,
        "the pass sealed its cut at the reserved end"
    );
    let read = published_over(
        (&mut host, &mut possible),
        (&read, own, Some(named())),
        (&proof, storage.capture_epoch()),
        &entries,
    )
    .unwrap();
    assert_eq!(
        (read.value().cut, read.value().ancestry.as_slice()),
        (2, &[][..]),
        "the cut dropped the tenure's suffix"
    );
    let commits = || records.0.borrow().commit_count(&record);
    let before = commits();
    records.schedule(Arm::Pass);
    records.schedule(Arm::Unavailable);
    let (stepped, _) =
        suffix_step_under_refused_bounds(&mut host, &mut possible, (read, own), &storage, bounds);
    records.0.borrow_mut().unschedule();
    let read = stepped.expect("the step needs no write after the continuation's");
    let continued = Suffix {
        session,
        start: 2,
        certified: 2,
        end: 4,
    };
    assert_eq!(read.value().ancestry.as_slice(), [continued]);
    assert_eq!(
        commits() - before,
        1,
        "the continuation's one write records its certified and reserved ends"
    );
    let recorded = storage.with_suffix(|log| log.recorded()).unwrap();
    assert_eq!(
        (recorded.certified, recorded.end),
        (2, 4),
        "the log holds the ends the continuation recorded"
    );
    assert_eq!(append(3), Ok(()), "the continued suffix admits again");
}

/// A Publish whose cut reached the tenure's bound of `J` blocks from its start drops the tenure's suffix; the next
/// store step writes nothing, keeps the handoff due and leaves the record's chain empty, so a successor's suffix
/// starts at the cut with all `J` blocks before it.
#[test]
fn a_publish_at_the_tenure_bound_is_followed_by_no_continuation() {
    use super::super::super::checkpoint::suffix_start;
    use super::super::super::checkpoint::tests::published_over;
    use super::super::super::recovery::suffix::SuffixRefusal;
    let storage = atomic(storage(1));
    let (records, mut possible) = named_store();
    let mut host = client(&records);
    let record = super::super::super::store::Key::Shard(shard());
    let read = host.read::<ShardRecord>(record).unwrap();
    let own = Own::of(read.value());
    let session = predecessor_session().get();
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 2,
        margin: 1,
    };
    let (mut read, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        (&storage, &[]),
        bounds,
    )
    .0
    .unwrap();
    assert!(opened);
    let start = storage.with_suffix(|log| log.recorded().start).unwrap();
    let bound = start + layout().units - DELTA;
    let remove = |n: u8| Record::Remove {
        identity: super::super::super::recovery::delta::Identity {
            key: super::super::super::publish_tests::key(n),
            allocation: 1,
            session,
            version: 1,
        },
        cause: Cause::Evict,
    };
    let append = |n: u8| {
        storage
            .with_suffix(|log| {
                let appended = log.append(1, &remove(n));
                log.seal_cut();
                if let Some((lsn, _)) = take(log) {
                    log.written(lsn);
                }
                appended.map(|_| ())
            })
            .unwrap()
    };
    // J appends, each refused at most once before a step extends or certifies past it.
    let mut n = 0;
    for attempt in 0.. {
        assert!(attempt < 64, "the log reaches its bound");
        match append(n) {
            Ok(()) => n += 1,
            Err(SuffixRefusal::Exhausted) => break,
            Err(SuffixRefusal::Reserved | SuffixRefusal::Uncertified) => {
                let (stepped, _) = suffix_step_under_refused_bounds(
                    &mut host,
                    &mut possible,
                    (read, own),
                    &storage,
                    bounds,
                );
                read = stepped.unwrap();
            }
            Err(refused) => panic!("{refused:?}"),
        }
    }
    assert_eq!(storage.with_suffix(|log| log.head()).unwrap(), bound);
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(&storage);
    let proof = storage.cut_intact((shard(), session), counter).unwrap();
    assert_eq!(proof.cut(), bound, "the pass sealed its cut at the bound");
    let read = published_over(
        (&mut host, &mut possible),
        (&read, own, Some(named())),
        (&proof, storage.capture_epoch()),
        &entries,
    )
    .unwrap();
    assert_eq!(
        (read.value().cut, read.value().ancestry.as_slice()),
        (bound, &[][..]),
        "the cut dropped the tenure's suffix"
    );
    let commits = || records.0.borrow().commit_count(&record);
    let before = commits();
    let (stepped, due) =
        suffix_step_under_refused_bounds(&mut host, &mut possible, (read, own), &storage, bounds);
    let read = stepped.expect("the step writes nothing");
    assert_eq!(commits(), before, "no continuation past the bound");
    assert!(due.is_some_and(|due| due.handoff), "the handoff stays due");
    assert_eq!(read.value().ancestry.as_slice(), &[][..]);
    assert_eq!(
        suffix_start(read.value()),
        bound,
        "a successor's suffix starts at the cut"
    );
}

/// A headroom eviction the suffix refuses leaves its victim serving, and maintenance counts the refusal and ends the
/// stage with no more work, so the owner rests instead of retrying a removal no record fits.
#[test]
fn a_headroom_eviction_the_suffix_refuses_ends_the_stage_with_no_more_work() {
    let marks = super::super::config::VolumeWatermarks {
        low_units: 4,
        min_free_slots: 63,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storage = super::sim_tests::storage_with(1, Some(marks));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    for n in 1..=2 {
        drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    // A closed log stays required, so it refuses every removal record.
    storage.with_suffix(SuffixLog::close).unwrap();
    let maintained = storage.maintain(&mut WorkBudget::new(1 << 20)).unwrap();
    let super::super::super::Maintained::Open(report) = maintained else {
        panic!("{maintained:?}")
    };
    assert_eq!(report.suffix_refused, 1, "{report:?}");
    assert!(report.headroom.done, "{report:?}");
    assert!(!report.more_work, "{report:?}");
    assert_eq!(
        served(&storage, &mut dev.volume, &dev.control, &key(1)),
        Some(bytes(&key(1), &[1; 40])),
        "the refused victim still serves"
    );
    assert_eq!(
        served(&storage, &mut dev.volume, &dev.control, &key(2)),
        Some(bytes(&key(2), &[2; 40]))
    );
}

/// A maintenance call times the records of its evictions by the sample its expiry stage took. The clock moves a millisecond at each later reading. By hand: the block that the call's first eviction opens counts from `CALL`, so 10 ms past `CALL` it is 10 ms old, and it is due no later than one that counts from its record's own time. A removal that reads the clock for its record opens the block at `CALL` and 1 ms, and the block reads 9 ms.
#[test]
fn an_eviction_s_block_counts_its_age_from_its_call_s_sample() {
    const CALL: u64 = 1_000_000_000;
    const MILLISECOND: u64 = 1_000_000;
    let marks = super::super::config::VolumeWatermarks {
        low_units: 4,
        min_free_slots: 63,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storage = super::sim_tests::storage_with(1, Some(marks));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    for n in 1..=3 {
        drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let blocks = |storage: &Storage<TestPlatform>| storage.suffix_backlog().unwrap().blocks;
    assert_eq!(blocks(&storage), 0, "premise: no record waits");
    let readings: Vec<Option<u64>> = (0..8).map(|n| Some(CALL + n * MILLISECOND)).collect();
    storage.platform.ticks(&readings);
    let maintained = storage.maintain(&mut WorkBudget::new(1 << 20)).unwrap();
    let super::super::super::Maintained::Open(report) = maintained else {
        panic!("{maintained:?}")
    };
    assert_eq!(report.evicted, 2, "premise: {report:?}");
    storage.platform.ticks(&[Some(CALL + 10 * MILLISECOND)]);
    let backlog = storage.suffix_backlog().unwrap();
    assert_eq!(
        (backlog.blocks, backlog.age_ns),
        (1, Some(10 * MILLISECOND))
    );
}

/// After warm takeover, reads miss for every evicted key and return the published bytes for the surviving key.
#[test]
fn a_crash_behind_three_calls_that_evicted_five_members_revives_none_of_them() {
    use super::super::super::recovery::delta::Identity;
    let marks = super::super::config::VolumeWatermarks {
        low_units: 4,
        min_free_slots: 63,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storage = super::sim_tests::storage_with(1, Some(marks));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let media = dev.control.shared_media();
    let session = predecessor_session().get();
    let suffix = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let records = shard_store_with(named(), false, 4, (0, &[suffix]));
    let published: Vec<(u8, AllocationId)> = (1..=6)
        .map(|n| {
            let lease = publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap();
            (n, lease.id())
        })
        .collect();
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    let mut host = client(&records);
    let read = host
        .read::<ShardRecord>(super::super::super::store::Key::Shard(shard()))
        .unwrap();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
    entry_cap::publish_pass(
        &storage,
        &mut dev,
        (&mut host, &mut possible),
        (&read, Own::of(read.value()), Some(named())),
        (session, counter),
    );
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);

    let head = log(&storage).1;
    let mut removed = Vec::new();
    let calls = [(); 3].map(|()| {
        let mut report = super::super::super::MaintainReport::default();
        let maintained =
            storage.maintain_into(&mut WorkBudget::new(1 << 20), &mut report, |member| {
                removed.push(member);
            });
        assert_eq!(maintained, Ok(None));
        (report.evicted, report.suffix_refused)
    });
    assert_eq!(
        (calls, removed.len()),
        ([(2, 0), (2, 0), (1, 0)], 5),
        "premise: six members leave the slot watermark five short, and three calls take the five"
    );
    settle(&storage, &mut dev.volume, &dev.control);
    let name_of = |allocation: AllocationId| {
        (published.iter())
            .find(|(_, id)| *id == allocation)
            .map(|(n, _)| *n)
            .expect("a victim is a published member")
    };
    let victims: Vec<u8> = removed
        .iter()
        .map(|member| name_of(member.allocation))
        .collect();
    assert_eq!(
        victims,
        [1, 2, 3, 4, 5],
        "the calls take the five oldest publications, oldest first"
    );
    let expected: Vec<Identity> = (removed.iter().zip(&victims))
        .map(|(member, n)| Identity {
            key: key(*n),
            allocation: member.allocation.record_tag(),
            session,
            version: 0,
        })
        .collect();
    let recorded: Vec<Identity> = (head..log(&storage).1)
        .flat_map(|lsn| block_records(&dev.control, lsn))
        .filter_map(|record| match record {
            Record::Remove { identity, .. } => Some(identity),
            _ => None,
        })
        .collect();
    assert_eq!(
        recorded, expected,
        "the medium holds one removal record for each victim, in the order the calls reported them"
    );
    for n in 1..=6u8 {
        let expected = (n == 6).then(|| bytes(&key(n), &[n; 40]));
        assert_eq!(
            served(&storage, &mut dev.volume, &dev.control, &key(n)),
            expected,
            "the tenure serves key {n} behind the calls as its eviction says"
        );
    }
    assert!(
        dev.control.held().is_empty(),
        "premise: the device holds no command of the tenure at the crash"
    );
    drop(dev);

    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    let seen = takeover(
        &records,
        &media,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            (1..=6u8)
                .map(|n| {
                    let found = lookup(&mut reader, &key(n), 4)
                        .map(|lease| read_back(volume, control, &lease).bytes);
                    (n, found)
                })
                .collect::<Vec<_>>()
        },
    );
    for (n, found) in seen {
        if victims.contains(&n) {
            assert!(
                matches!(found, Err(LookupError::Missing)),
                "the restart revived victim {n}: {found:?}"
            );
        } else {
            assert_eq!(
                found.ok(),
                Some(bytes(&key(n), &[n; 40])),
                "the member the call kept serves behind the restart"
            );
        }
    }
}

#[test]
fn a_crash_behind_an_object_that_left_for_two_failed_reads_revives_it_not() {
    a_crash_behind_an_object_that_left(crate::bind::DeviceKind::Nvme, false);
}

#[test]
fn a_crash_behind_an_object_that_left_for_a_body_wrong_twice_on_ebs_revives_it_not() {
    a_crash_behind_an_object_that_left(crate::bind::DeviceKind::Ebs, true);
}

fn a_crash_behind_an_object_that_left(kind: crate::bind::DeviceKind, changed: bool) {
    use super::super::super::failed_read_leaves_tests::{UNRECOVERED, held, reads, run, start};
    use super::super::super::record::HeaderMismatch;
    use super::super::super::recovery::delta::Identity;
    const LEFT: u8 = 3;
    let marks = super::super::config::VolumeWatermarks {
        low_units: 4,
        min_free_slots: 1,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let _kind = held(kind);
    let storage = super::sim_tests::storage_with(1, Some(marks));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let media = dev.control.shared_media();
    let session = predecessor_session().get();
    let suffix = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let records = shard_store_with(named(), false, 4, (0, &[suffix]));
    let published: Vec<(u8, AllocationId)> = (1..=6)
        .map(|n| {
            let lease = publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap();
            (n, lease.id())
        })
        .collect();
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    let mut host = client(&records);
    let read = host
        .read::<ShardRecord>(super::super::super::store::Key::Shard(shard()))
        .unwrap();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
    entry_cap::publish_pass(
        &storage,
        &mut dev,
        (&mut host, &mut possible),
        (&read, Own::of(read.value()), Some(named())),
        (session, counter),
    );
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);

    let head = log(&storage).1;
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(LEFT), 4).unwrap();
    let object = lease.id();
    assert_eq!(
        Some(object),
        published
            .iter()
            .find(|(n, _)| *n == LEFT)
            .map(|(_, id)| *id)
    );
    let from = reads(&dev.control).len();
    if changed {
        (dev.control).damage(start(&storage, object.slot_index()), 512);
    }
    dev.volume.read(lease, u64::MAX).unwrap();
    let ends = run(&mut dev, from, |_| {
        (!changed).then_some(Fault::Status(UNRECOVERED))
    });
    if changed {
        assert!(
            matches!(ends[..], [ReadStatus::HeaderMismatch(found)] if found != HeaderMismatch::Key),
            "{ends:?}"
        );
    } else {
        assert_eq!(ends, [ReadStatus::DeviceError]);
    }
    assert_eq!(reads(&dev.control).len() - from, 2);
    drop(reader);
    let mut removed = Vec::new();
    let mut report = super::super::super::MaintainReport::default();
    let maintained = storage.maintain_into(&mut WorkBudget::new(1 << 20), &mut report, |member| {
        removed.push(member.allocation);
    });
    assert_eq!(maintained, Ok(None));
    assert_eq!(
        (report.evicted, &removed[..], report.suffix_refused),
        (1, &[object][..], 0),
        "{report:?}"
    );
    settle(&storage, &mut dev.volume, &dev.control);
    let recorded: Vec<(Identity, Cause)> = (head..log(&storage).1)
        .flat_map(|lsn| block_records(&dev.control, lsn))
        .filter_map(|record| match record {
            Record::Remove { identity, cause } => Some((identity, cause)),
            _ => None,
        })
        .collect();
    let identity = Identity {
        key: key(LEFT),
        allocation: object.record_tag(),
        session,
        version: 0,
    };
    assert_eq!(recorded, [(identity, Cause::Evict)]);
    for n in 1..=6u8 {
        let expected = (n != LEFT).then(|| bytes(&key(n), &[n; 40]));
        assert_eq!(
            served(&storage, &mut dev.volume, &dev.control, &key(n)),
            expected,
            "{n}"
        );
    }
    assert!(dev.control.held().is_empty());
    drop(dev);

    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    let seen = takeover(
        &records,
        &media,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            (1..=6u8)
                .map(|n| {
                    let found = lookup(&mut reader, &key(n), 4)
                        .map(|lease| read_back(volume, control, &lease).bytes);
                    (n, found)
                })
                .collect::<Vec<_>>()
        },
    );
    for (n, found) in seen {
        if n == LEFT {
            assert!(matches!(found, Err(LookupError::Missing)), "{found:?}");
        } else {
            assert_eq!(found.ok(), Some(bytes(&key(n), &[n; 40])), "{n}");
        }
    }
}

#[test]
fn a_suffix_that_closes_behind_the_first_victim_ends_the_stage_and_keeps_the_second() {
    let marks = super::super::config::VolumeWatermarks {
        low_units: 4,
        min_free_slots: 63,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storage = super::sim_tests::storage_with(1, Some(marks));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    for n in 1..=6 {
        drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let mut removals = 0;
    let mut report = super::super::super::MaintainReport::default();
    let maintained = storage.maintain_into(&mut WorkBudget::new(1 << 20), &mut report, |_| {
        removals += 1;
        if removals == 1 {
            storage.with_suffix(SuffixLog::close).unwrap();
        }
    });
    assert_eq!(maintained, Ok(None));
    assert_eq!(
        (
            report.evicted,
            removals,
            report.suffix_refused,
            report.headroom.done,
            report.more_work
        ),
        (1, 1, 1, true, true),
        "{report:?}"
    );
    for n in 1..=6u8 {
        let expected = (n > 1).then(|| bytes(&key(n), &[n; 40]));
        assert_eq!(
            served(&storage, &mut dev.volume, &dev.control, &key(n)),
            expected,
            "key {n}"
        );
    }
}

/// A block write's terminal that arrives while a membership change holds the capture mutex stays parked, with the
/// durable prefix and the published prefix word unchanged, and the next stage after the mutex is free gives the same
/// result to the log.
#[test]
fn a_delta_terminal_parked_behind_a_held_capture_mutex_is_applied_once_the_mutex_is_free() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    let lsn = storage.with_suffix(|log| log.head()).unwrap();
    storage.with_suffix(SuffixLog::seal_cut).unwrap();
    assert_eq!(
        (storage.pool().suffix_due).load(std::sync::atomic::Ordering::Relaxed),
        0,
        "the accessor publishes the sealed block's due time"
    );
    let staged = |dev: &Device<'_, '_>| {
        (dev.volume.metadata.commands[JOURNAL].as_ref()).map(|command| command.target)
    };
    for _ in 0..8 {
        if staged(&dev) == Some(Target::Delta(lsn)) {
            break;
        }
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(staged(&dev), Some(Target::Delta(lsn)));
    let prefix = || (dev.volume.journal_words.prefix).load(std::sync::atomic::Ordering::Acquire);
    let before = prefix();
    let held = storage.pool().capture_lock().unwrap();
    for _ in 0..4 {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        dev.volume.metadata.delta,
        Some((lsn, true)),
        "the terminal is parked"
    );
    let possible = PossiblyNamed::new((shard(), predecessor_session().get()), layout(), None);
    assert_eq!(
        dev.volume.stage_unit_read(&possible, (0, 0)),
        Ok(()),
        "a checkpoint unit is staged beside the parked result"
    );
    assert_eq!(prefix(), before, "no stage gave the log the result");
    assert_eq!(held.suffix.durable(), lsn);
    drop(held);
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(storage.with_suffix(|log| log.durable()), Ok(lsn + 1));
    assert_eq!(prefix(), lsn + 1);
}

/// A stage of the delta writer that finds the capture mutex held raises the pool's count by one. With a block's
/// terminal parked behind a held mutex, one tick's stage is one lost try, and the stages behind the mutex's release
/// add nothing.
#[test]
fn a_delta_stage_on_a_held_capture_mutex_raises_the_pool_s_count_by_one() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    let lsn = storage.with_suffix(|log| log.head()).unwrap();
    storage.with_suffix(SuffixLog::seal_cut).unwrap();
    let staged = |dev: &Device<'_, '_>| {
        (dev.volume.metadata.commands[JOURNAL].as_ref()).map(|command| command.target)
    };
    for _ in 0..8 {
        if staged(&dev) == Some(Target::Delta(lsn)) {
            break;
        }
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(staged(&dev), Some(Target::Delta(lsn)));
    let lost = || storage.pool_report().expect("a live pool").capture_lost;
    let held = storage.pool().capture_lock().unwrap();
    for _ in 0..4 {
        if dev.volume.metadata.delta.is_some() {
            break;
        }
        tick(&mut dev.volume, &dev.control);
    }
    let parked = (dev.volume.metadata.delta, lost());
    tick(&mut dev.volume, &dev.control);
    let behind = lost();
    drop(held);
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(
        parked.0,
        Some((lsn, true)),
        "premise: the terminal is parked"
    );
    assert_eq!(behind, parked.1 + 1, "the stage's one try");
    assert_eq!(lost(), behind, "a stage over a free mutex adds nothing");
}

/// What a delta terminal lands on once its block is outstanding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Landing {
    /// The volume's own log under its own tenure.
    Own,
    /// The volume's log after a successor session of the same shard began to serve.
    LaterTenure,
    /// The volume's log with its pair dropped behind the outstanding block.
    NoPair,
}

/// Seals one block of a tenure's log, brings it to the journal cell, plants `landing` and runs the one poll its
/// terminal, written or failed, lands in. Under `Own` the poll adopts the terminal and the prefix moves. Under
/// the other landings the metadata ends `MetadataFailed` with the terminal parked, the block outstanding, the
/// durable prefix and the prefix word where they were, the retry state kept, nothing staged, no clock sampled
/// and no further write.
fn delta_terminal_lands(landing: Landing, written: bool) {
    let arm = format!("{landing:?}, written {written}");
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    let lsn = storage.with_suffix(|log| log.head()).unwrap();
    storage.with_suffix(SuffixLog::seal_cut).unwrap();
    let staged = |dev: &Device<'_, '_>| {
        (dev.volume.metadata.commands[JOURNAL].as_ref()).map(|command| command.target)
    };
    for _ in 0..8 {
        if staged(&dev) == Some(Target::Delta(lsn)) {
            break;
        }
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        (staged(&dev), dev.volume.metadata.delta),
        (Some(Target::Delta(lsn)), None),
        "{arm}: premise: the block is in the journal cell and no terminal is parked"
    );
    if !written {
        let (token, _) = *submitted(&dev.control, Operation::Write).last().unwrap();
        dev.control
            .fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
    }
    let kept = || {
        storage
            .with_suffix(|log| (log.pending(), log.queued(), log.durable(), log.is_open()))
            .unwrap()
    };
    let prefix = || (dev.volume.journal_words.prefix).load(std::sync::atomic::Ordering::Acquire);
    let pair = |dev: &Device<'_, '_>| (dev.volume.tenure().shard(), dev.volume.tenure().get());
    let own = pair(&dev);
    if landing == Landing::NoPair {
        storage.with_suffix(SuffixLog::drop_pair).unwrap();
    }
    assert_eq!(
        storage.with_suffix(|log| log.tenure()),
        Ok((landing != Landing::NoPair).then_some(own)),
        "{arm}: premise: the log's pair"
    );
    let before = (kept(), prefix());
    assert_eq!(
        before,
        ((false, (1, 0), lsn, true), lsn),
        "{arm}: premise: the one sealed block is outstanding at the durable prefix"
    );
    let writes = submitted(&dev.control, Operation::Write).len();
    dev.volume.metadata.delta_retry = (u64::MAX - 1, 1);
    if landing == Landing::LaterTenure {
        dev.volume
            .serve_tenure(super::super::super::recovery::session_at(3, 4));
        let later = pair(&dev);
        assert_eq!(
            (later.0, later.1 > own.1),
            (own.0, true),
            "{arm}: premise: a successor session of the same shard serves"
        );
    }
    let samples = storage.platform.samples_taken();
    tick(&mut dev.volume, &dev.control);
    if landing == Landing::Own {
        assert_eq!(
            (kept(), prefix(), dev.volume.metadata.delta),
            ((false, (0, 0), lsn + 1, true), lsn + 1, None),
            "{arm}: the control adopts the terminal and the prefix moves"
        );
        assert_eq!(dev.volume.metadata_outcome(), MetadataOutcome::Open);
        return;
    }
    assert_eq!(
        (kept(), prefix()),
        before,
        "{arm}: the outstanding block, the durable prefix and the prefix word stay"
    );
    assert_eq!(
        dev.volume.metadata.delta,
        Some((lsn, written)),
        "{arm}: the terminal landed and stays parked"
    );
    assert_eq!(
        dev.volume.metadata.delta_retry,
        (u64::MAX - 1, 1),
        "{arm}: the retry time and count stay"
    );
    assert!(
        dev.volume.metadata.commands[JOURNAL].is_none(),
        "{arm}: nothing is staged"
    );
    assert_eq!(
        dev.volume.metadata_outcome(),
        MetadataOutcome::MetadataFailed,
        "{arm}"
    );
    assert!(storage.is_closed(), "{arm}: admission closes");
    assert_eq!(
        storage.platform.samples_taken(),
        samples,
        "{arm}: no clock is sampled"
    );
    assert_eq!(
        submitted(&dev.control, Operation::Write).len(),
        writes,
        "{arm}: no further write"
    );
}

#[test]
fn a_delta_terminal_that_lands_under_a_later_tenure_fails_the_metadata_and_moves_no_prefix() {
    for written in [true, false] {
        delta_terminal_lands(Landing::LaterTenure, written);
    }
}

/// The drain tests the log's pair once, ahead of every use of the log, and reads a log that holds a record and no
/// pair as it reads a log of another pair. The case drops the pair of a log whose one block is outstanding, a state
/// no production path builds, before the block's terminal lands: one poll ends the metadata `MetadataFailed` with
/// the terminal parked, the block outstanding, the durable prefix and the prefix word where they were, the retry
/// state kept, nothing staged and no clock sampled. The control keeps the pair: the same poll adopts a written
/// terminal, the prefix moves and the metadata stays open.
#[test]
fn a_delta_terminal_that_lands_on_a_log_with_a_block_and_no_pair_fails_the_metadata_and_moves_no_prefix()
 {
    for (landing, written) in [
        (Landing::NoPair, true),
        (Landing::NoPair, false),
        (Landing::Own, true),
    ] {
        delta_terminal_lands(landing, written);
    }
}

/// A delta write the device refuses for good while it stays live parks a failed result: the metadata stays open, the
/// durable prefix stays put and the removed slot stays held, and the next stage resends the retained block to its
/// own unit, whose persistence then returns the slot.
#[test]
fn a_delta_write_the_device_refuses_keeps_its_block_and_the_next_stage_resends_it() {
    use super::super::super::device::{RefusalReason, SubmitRefusal};
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let free = units(&storage).0;
    let remove = storage.with_suffix(|log| log.head()).unwrap();
    let mut budget = WorkBudget::new(1 << 20);
    assert!(
        storage
            .invalidate(&key(1), 4, &mut budget)
            .unwrap()
            .removed
            .is_some()
    );
    dev.control.refuse_next(SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    });
    let prefix = || (dev.volume.journal_words.prefix).load(std::sync::atomic::Ordering::Acquire);
    for _ in 0..8 {
        if dev.volume.metadata.delta == Some((remove, false)) {
            break;
        }
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        dev.volume.metadata.delta,
        Some((remove, false)),
        "the refusal parked a failed result"
    );
    assert_eq!(dev.volume.metadata_outcome(), MetadataOutcome::Open);
    assert_eq!(prefix(), remove);
    serve(&storage);
    assert_eq!(
        units(&storage).0,
        free,
        "the slot waits for its REMOVE block"
    );
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(prefix(), remove + 1);
    assert_eq!(
        delta_units(&dev.control)
            .iter()
            .filter(|&&unit| unit == DELTA + remove)
            .count(),
        1,
        "the refused submit wrote nothing and the resend wrote the block once"
    );
    assert!(matches!(
        block_records(&dev.control, remove)[..],
        [Record::Remove { identity, cause: Cause::Invalidate }] if identity.key == key(1)
    ));
    serve(&storage);
    assert!(
        units(&storage).0 > free,
        "the slot returned once its block persisted"
    );
}

#[test]
fn a_journal_block_refused_at_each_try_ends_the_metadata_and_counts_each_try_as_a_failed_write() {
    use super::super::super::device::{RefusalReason, SubmitRefusal};
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    settle(&storage, &mut dev.volume, &dev.control);
    let mut budget = WorkBudget::new(1 << 20);
    let removed = storage.invalidate(&key(1), 4, &mut budget).unwrap();
    assert!(removed.removed.is_some());
    let tries = u64::from(dev.volume.metadata.retries) + 1;
    for _ in 0..tries {
        dev.control.refuse_next(SubmitRefusal {
            reason: RefusalReason::InvalidRange,
            code: None,
        });
    }
    let counts = |dev: &Device<'_, '_>| {
        let report = dev.volume.report;
        (
            report.metadata_refused,
            report.write_errors,
            report.metadata_submitted,
        )
    };
    let (refused, failed, sent) = counts(&dev);
    for _ in 0..64 {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        dev.volume.metadata_outcome(),
        MetadataOutcome::MetadataFailed
    );
    assert_eq!(counts(&dev), (refused + tries, failed + tries, sent));
}

#[test]
fn a_delta_write_refused_device_gone_loses_the_volume_and_counts_no_failed_result() {
    use super::super::super::device::{RefusalReason, SubmitRefusal};
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    settle(&storage, &mut dev.volume, &dev.control);
    let remove = storage.with_suffix(|log| log.head()).unwrap();
    let mut budget = WorkBudget::new(1 << 20);
    assert!(
        storage
            .invalidate(&key(1), 4, &mut budget)
            .unwrap()
            .removed
            .is_some()
    );
    let refused = dev.volume.report.metadata_refused;
    dev.control.refuse_next(SubmitRefusal {
        reason: RefusalReason::DeviceGone,
        code: None,
    });
    for _ in 0..8 {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        dev.volume.report.metadata_refused,
        refused + 1,
        "premise: the device refused the block's submit"
    );
    assert_eq!(
        (
            dev.volume.is_lost(),
            dev.volume.metadata.delta,
            dev.volume.metadata.delta_retry.1,
            dev.volume.metadata_outcome()
        ),
        (true, None, 0, MetadataOutcome::Open),
        "the refusal loses the volume and spends none of the block's retries"
    );
    assert!(
        !delta_units(&dev.control).contains(&(DELTA + remove)),
        "the block's unit takes no write"
    );
}

/// The recovery I/O share counts a suffix block once for each time the log hands it out for writing: a delta write
/// the device refuses for good keeps its block's bytes in the share window, and the resend charges the block again,
/// so the window's peak reads three blocks where the device accepted two. Every poll of the fixture reads tick 0, so
/// the three charges fall in the share's first window.
#[test]
fn a_delta_block_the_device_refuses_counts_in_the_share_window_once_for_each_take() {
    use super::super::super::device::{RefusalReason, SubmitRefusal};
    const BLOCK: u64 = IO_UNIT as u64;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    settle(&storage, &mut dev.volume, &dev.control);
    let window = |dev: &Device<'_, '_>| {
        let report = dev.volume.recovery_report();
        (report.io_peak_bytes, report.io_saturated_windows)
    };
    let commands = |dev: &Device<'_, '_>| {
        let report = &dev.volume.report;
        (report.metadata_refused, report.metadata_submitted)
    };
    assert_eq!(window(&dev), (BLOCK, 0), "the INSERT's block");
    let (refused, submitted) = commands(&dev);
    let remove = storage.with_suffix(|log| log.head()).unwrap();
    let mut budget = WorkBudget::new(1 << 20);
    assert!(
        storage
            .invalidate(&key(1), 4, &mut budget)
            .unwrap()
            .removed
            .is_some()
    );
    dev.control.refuse_next(SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    });
    for _ in 0..8 {
        if dev.volume.metadata.delta == Some((remove, false)) {
            break;
        }
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(dev.volume.metadata.delta, Some((remove, false)));
    assert_eq!(commands(&dev), (refused + 1, submitted));
    assert_eq!(
        window(&dev),
        (2 * BLOCK, 0),
        "the refused write keeps its block's charge"
    );
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(commands(&dev), (refused + 1, submitted + 1));
    assert_eq!(
        window(&dev),
        (3 * BLOCK, 0),
        "the resend charges the block again"
    );
    assert_eq!(
        delta_units(&dev.control),
        [DELTA + remove - 1, DELTA + remove],
        "the device accepted one write of each block"
    );
}

/// With a certification and an extension both due, the store step sends one write of the record.
/// A write the store answers `Arm::Unavailable` commits nothing, and the log keeps both ends.
/// A write the store applies behind `Arm::Timeout` raises both ends in the record, and the log keeps both ends.
/// The log then refuses the append at the reserved end it holds, which lies below the record's reserved end.
/// Both refused steps return `handoff`. After a fresh read, the next step brings the log's certified and reserved ends up to the record's ends.
#[test]
fn a_store_step_whose_extension_the_store_refuses_leaves_the_log_at_the_committed_end() {
    use super::super::super::checkpoint::WriteRefused;
    use super::super::super::recovery::suffix::SuffixRefusal;
    let storage = atomic(storage(1));
    let (records, mut possible) = named_store();
    let mut host = client(&records);
    let record = super::super::super::store::Key::Shard(shard());
    let read = host.read::<ShardRecord>(record).unwrap();
    let own = Own::of(read.value());
    let session = predecessor_session().get();
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 2,
        margin: 21,
    };
    let (read, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        (&storage, &[]),
        bounds,
    )
    .0
    .unwrap();
    assert!(opened);
    let remove = Record::Remove {
        identity: super::super::super::recovery::delta::Identity {
            key: key(1),
            allocation: 1,
            session,
            version: 1,
        },
        cause: Cause::Evict,
    };
    let block = || {
        let appended = storage.with_suffix(|log| {
            let appended = log.append(1, &remove);
            log.seal_cut();
            if let Some((lsn, _)) = take(log) {
                log.written(lsn);
            }
            appended.map(|_| (log.head(), log.durable()))
        });
        appended.unwrap()
    };
    let ends = |suffix: Suffix| (suffix.certified, suffix.end);
    let logged = || ends(storage.with_suffix(|log| log.recorded()).unwrap());
    let stored =
        |read: &crate::storage::store::Read<ShardRecord>| ends(read.value().ancestry.as_slice()[0]);
    let commits = || records.0.borrow().commit_count(&record);
    let handoff = Some(SuffixDue {
        handoff: true,
        publication: false,
    });
    assert_eq!(block(), Ok((1, 1)), "premise: one durable block");
    let extends = storage.with_suffix(|log| log.needs_extension(bounds.margin));
    assert_eq!(
        (extends, logged(), stored(&read)),
        (Ok(true), (0, 2), (0, 2)),
        "premise: both ends are due over the opening's reservation"
    );
    let before = commits();

    records.schedule(Arm::Unavailable);
    let (refused, due) =
        suffix_step_under_refused_bounds(&mut host, &mut possible, (read, own), &storage, bounds);
    assert!(
        matches!(refused, Err(WriteRefused::Store(_))),
        "{refused:?}"
    );
    assert_eq!(
        (logged(), commits() - before, due),
        ((0, 2), 0, handoff),
        "a write that commits nothing moves neither end, and head 1 lies within the margin 21 of start + J = 22"
    );

    let read = host.read::<ShardRecord>(record).unwrap();
    records.schedule(Arm::Timeout { commit: true });
    let (refused, due) =
        suffix_step_under_refused_bounds(&mut host, &mut possible, (read, own), &storage, bounds);
    assert!(
        matches!(refused, Err(WriteRefused::Store(_))),
        "{refused:?}"
    );
    let read = host.read::<ShardRecord>(record).unwrap();
    assert_eq!(
        (stored(&read), commits() - before),
        ((1, 3), 1),
        "the store applied one write that holds both ends"
    );
    assert_eq!(
        (logged(), due),
        ((0, 2), handoff),
        "the log takes neither end of a write the store left unknown"
    );
    assert_eq!(block(), Ok((2, 2)), "block 1 lies below the log's end 2");
    assert_eq!(
        block(),
        Err(SuffixRefusal::Reserved),
        "block 2 lies at the log's end 2 and below the record's end 3"
    );

    let read =
        suffix_step_under_refused_bounds(&mut host, &mut possible, (read, own), &storage, bounds)
            .0
            .unwrap();
    assert_eq!(
        (stored(&read), logged(), commits() - before),
        ((2, 4), (2, 4), 2),
        "one more commit raises both ends to the sample's, and the log takes both"
    );
}

/// When certification and extension are both due, `reserve_suffix` returns `Chain` because the extension exceeds the record's bound. Only certification issues a request.
/// The step commits the certification as its sole request, advances the log's certified end to 5, and returns `WriteRefused::Chain`.
#[test]
fn a_store_step_whose_reservation_is_refused_before_its_request_sends_the_certification_alone() {
    use super::super::super::checkpoint::WriteRefused;
    use super::super::super::device::BlockWrite;
    use super::super::super::store::Key;
    let session = predecessor_session().get();
    let tenure = (shard(), session);
    let mine = Suffix {
        session,
        start: 4,
        certified: 4,
        end: 9,
    };
    let earlier = Suffix {
        session: session - 2,
        start: 2,
        certified: 4,
        end: 4,
    };
    let region = super::super::super::recovery::delta::blocks(&layout());
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: region,
        margin: 21,
    };
    let remove = Record::Remove {
        identity: super::super::super::recovery::delta::Identity {
            key: key(1),
            allocation: 1,
            session,
            version: 1,
        },
        cause: Cause::Evict,
    };
    // The log opens over floor 4, so its capacity is `4 + region`. The record's floor is 2, so it admits a reserved
    // end up to `2 + region`.
    let key = Key::Shard(shard());
    let storage = storage(1);
    storage.set_attached_pair(tenure).unwrap();
    storage.set_attached_layout(layout()).unwrap();
    storage.set_block_write(BlockWrite::Atomic).unwrap();
    let records = restart_tests::store(
        ShardRecord {
            checkpoint: Some(named()),
            cut: 2,
            ancestry: Ancestry::new(&[earlier, mine]).unwrap(),
            ..restart_tests::shard_record(4)
        },
        restart_tests::volume_record(),
    );
    let sampled = storage.with_suffix(|log| {
        let identity = (Crc32c::detect(), shard());
        assert!(log.open(identity, (SUFFIX_LIMITS, &layout()), mine, 4));
        log.append(1, &remove).unwrap();
        log.seal_cut();
        let (lsn, _) = take(log).unwrap();
        log.written(lsn);
        (log.durable(), log.extension(bounds.step, bounds.margin))
    });
    assert_eq!(
        sampled,
        Ok((5, Some(4 + region))),
        "premise: block 4 is durable past the certified end 4, and the extension to the capacity is due"
    );
    let mut host = client(&records);
    let read = host.read::<ShardRecord>(key).unwrap();
    let own = Own::of(read.value());
    let mut possible = PossiblyNamed::new(tenure, layout(), Some(named()));
    let sent = || {
        let store = records.0.borrow();
        (store.requests(&key), store.commit_count(&key) as u64)
    };
    let before = sent();
    let (stepped, due) = suffix_step(&mut host, &mut possible, (read, own), &storage, bounds);
    let after = sent();
    assert_eq!(
        (stepped.err(), due.is_some()),
        (Some(WriteRefused::Chain), true),
        "the step returns the reservation's refusal beside its signals"
    );
    assert_eq!(
        (after.0 - before.0, after.1 - before.1),
        (1, 1),
        "the certification is the step's one request, and it commits"
    );
    let certified = Suffix {
        certified: 5,
        ..mine
    };
    let stored = host.read::<ShardRecord>(key).unwrap();
    assert_eq!(
        stored.value().ancestry.as_slice(),
        [earlier, certified],
        "the record holds the certified end 5 and the reserved end 9"
    );
    assert_eq!(
        storage.with_suffix(|log| log.recorded()),
        Ok(certified),
        "the log takes the certified end and keeps its reserved end"
    );
}

/// Each arm's boolean gives the expected `inherited` flag: either a checkpoint or a suffix from another session makes the record inherited.
fn committed_arms(session: u64) -> [(&'static str, Committed, bool); 3] {
    let earlier = Suffix {
        session: session - 2,
        start: 3,
        certified: 4,
        end: 4,
    };
    let checkpoint = NamedCheckpoint {
        session: session - 2,
        ..named()
    };
    [
        ("its own checkpoint and suffix", (named(), None), false),
        ("an earlier checkpoint", (checkpoint, None), true),
        ("an earlier suffix", (named(), Some(earlier)), true),
    ]
}

type Committed = (NamedCheckpoint, Option<Suffix>);

fn open_below_the_cut(
    write: super::super::super::device::BlockWrite,
    mine: Suffix,
    (attached, logged): (
        (crate::net::ownership::Shard, u64),
        (crate::net::ownership::Shard, u64),
    ),
    (checkpoint, earlier): Committed,
) -> (Storage<TestPlatform>, Shared) {
    let storage = storage(1);
    storage.set_attached_pair(attached).unwrap();
    storage.set_attached_layout(layout()).unwrap();
    storage.set_block_write(write).unwrap();
    let chain = Vec::from_iter(earlier.into_iter().chain([mine]));
    let records = restart_tests::store(
        ShardRecord {
            checkpoint: Some(checkpoint),
            // A stored ancestry's first suffix ends above the record's cut.
            cut: earlier.map_or(4, |earlier| earlier.end - 1),
            ancestry: Ancestry::new(&chain).unwrap(),
            ..restart_tests::shard_record(4)
        },
        restart_tests::volume_record(),
    );
    let opened = storage.with_suffix(|log| {
        let recorded = Suffix {
            session: logged.1,
            ..mine
        };
        let opened = log.open(
            (Crc32c::detect(), logged.0),
            (SUFFIX_LIMITS, &layout()),
            recorded,
            0,
        );
        log.inherits(true);
        opened
    });
    assert_eq!(
        opened,
        Ok(true),
        "premise: the log opens at floor 0, inherited"
    );
    (storage, records)
}

#[test]
fn an_opening_over_a_log_of_another_shard_session_or_generation_leaves_the_log_and_its_flag() {
    use super::super::super::device::BlockWrite;
    let session = predecessor_session().get();
    let other = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    let tenure = (shard(), session);
    let generation = (shard(), session + (1 << 32));
    let mine = Suffix {
        session,
        start: 4,
        certified: 4,
        end: 9,
    };
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 2,
        margin: 1,
    };
    let slots = layout().entries as usize + 1;
    let record = super::super::super::store::Key::Shard(shard());
    let logs = [
        (other, session),
        (shard(), session + 2),
        (shard(), session - 2),
        generation,
        tenure,
    ];
    for ((write, logged, seeded), (source, committed, derived)) in
        [BlockWrite::Atomic, BlockWrite::Sealed]
            .into_iter()
            .flat_map(|write| logs.map(|logged| (write, logged)))
            .flat_map(|(write, logged)| [true, false].map(|seeded| (write, logged, seeded)))
            .flat_map(|arm| committed_arms(session).map(|committed| (arm, committed)))
    {
        let arm = format!(
            "{write:?}: the log of {logged:?}, inherited {seeded}, a record of {source}, derived {derived}"
        );
        let (storage, records) = open_below_the_cut(write, mine, (tenure, logged), committed);
        storage.with_suffix(|log| log.inherits(seeded)).unwrap();
        let mut possible = PossiblyNamed::new(tenure, layout(), Some(named()));
        let mut host = client(&records);
        let read = host.read::<ShardRecord>(record).unwrap();
        let own = Own::of(read.value());
        let state = || {
            storage
                .with_suffix(|log| (log.tenure(), log.is_open(), log.capacity(), log.recorded()))
                .unwrap()
        };
        let inherited = || {
            storage
                .with_suffix(|log| log.past_entry_cap(0, slots))
                .unwrap()
        };
        let requests = || records.0.borrow().requests(&record);
        let (before, sent) = (state(), requests());
        assert_eq!(inherited(), seeded, "{arm}: premise: the seeded flag");
        let opened = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (read.clone(), own),
            (&storage, &[]),
            bounds,
        )
        .0;
        let (returned, opened) = opened.unwrap_or_else(|refused| panic!("{arm}: {refused:?}"));
        assert_eq!(
            (returned.version(), *returned.value(), opened),
            (read.version(), *read.value(), false),
            "{arm}: the call returns its read, unopened"
        );
        assert_eq!(state(), before, "{arm}: the log stays as found");
        assert_eq!(requests(), sent, "{arm}: no store request");
        assert_eq!(
            inherited(),
            if logged == tenure { derived } else { seeded },
            "{arm}: the flag stays for a log of another pair, and the control takes the record's"
        );
    }
}

#[test]
fn a_store_step_and_an_opening_over_a_log_with_a_record_and_no_pair_leave_the_log_and_its_flag() {
    use super::super::super::device::BlockWrite;
    let session = predecessor_session().get();
    let tenure = (shard(), session);
    let mine = Suffix {
        session,
        start: 4,
        certified: 4,
        end: 9,
    };
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 6,
        margin: 21,
    };
    let slots = layout().entries as usize + 1;
    let record = super::super::super::store::Key::Shard(shard());
    let remove = Record::Remove {
        identity: super::super::super::recovery::delta::Identity {
            key: key(1),
            allocation: 1,
            session,
            version: 1,
        },
        cause: Cause::Evict,
    };
    let (source, committed, derived) = committed_arms(session)[1];
    assert!(derived, "premise: a record of {source} is inherited");
    let earlier = committed_arms(session)[2].1.1.unwrap();
    for (paired, opening, certify) in [
        (false, false, false),
        (false, true, false),
        (true, false, false),
        (true, true, false),
        (false, true, true),
        (true, true, true),
    ] {
        let arm = format!("paired {paired}, opening {opening}, certify {certify}");
        let (earlier, mine) = if certify {
            let open_end = Suffix {
                certified: 3,
                end: 5,
                ..earlier
            };
            let behind = Suffix {
                start: 5,
                certified: 5,
                end: 10,
                ..mine
            };
            (open_end, behind)
        } else {
            (earlier, mine)
        };
        let logged = if paired && certify {
            (shard(), session + 2)
        } else {
            tenure
        };
        let committed = if certify {
            (named(), Some(earlier))
        } else {
            committed
        };
        let (storage, records) =
            open_below_the_cut(BlockWrite::Atomic, mine, (tenure, logged), committed);
        let seeded = storage.with_suffix(|log| {
            log.inherits(false);
            log.append(1, &remove).unwrap();
            if !paired {
                log.drop_pair();
            }
            (log.tenure(), log.idle())
        });
        assert_eq!(
            seeded,
            Ok((paired.then_some(logged), false)),
            "{arm}: premise: the log's pair, and its open block holds the record"
        );
        // The capture mutex's own guard reads every field of the log.
        let whole = || format!("{:?}", storage.pool().capture_lock().unwrap().suffix);
        let inherited = || {
            storage
                .with_suffix(|log| log.past_entry_cap(0, slots))
                .unwrap()
        };
        let mut possible = PossiblyNamed::new(tenure, layout(), Some(named()));
        let mut host = client(&records);
        let read = host.read::<ShardRecord>(record).unwrap();
        let own = Own::of(read.value());
        let requests = || records.0.borrow().requests(&record);
        let (before, sent) = (whole(), requests());
        assert!(!inherited(), "{arm}: premise: the seeded flag");
        let (returned, due) = if opening {
            let ends = [(earlier.session, earlier.end - 1)];
            let opened = open_suffix(
                &mut host,
                &mut possible,
                (read.clone(), own),
                (&storage, &ends[..usize::from(certify)]),
                bounds,
            )
            .0;
            let (returned, opened) = opened.unwrap_or_else(|refused| panic!("{arm}: {refused:?}"));
            assert!(!opened, "{arm}: the used log is not opened again");
            (returned, None)
        } else {
            let (stepped, due) = suffix_step(
                &mut host,
                &mut possible,
                (read.clone(), own),
                &storage,
                bounds,
            );
            (
                stepped.unwrap_or_else(|refused| panic!("{arm}: {refused:?}")),
                due,
            )
        };
        if certify {
            assert_eq!(Some(returned.version()), read.version().next(), "{arm}");
            assert_eq!(
                returned.value().ancestry.as_slice(),
                &[
                    Suffix {
                        certified: 4,
                        ..earlier
                    },
                    mine
                ],
                "{arm}"
            );
            assert_eq!(
                requests(),
                sent + 1,
                "{arm}: one certification and no reservation"
            );
            assert_eq!(whole(), before, "{arm}: the log stays as found");
            continue;
        }
        if paired {
            assert!(
                inherited(),
                "{arm}: the control takes the record's flag into its own log"
            );
            assert_eq!(
                due.is_some(),
                !opening,
                "{arm}: the control's step samples its own log"
            );
            continue;
        }
        assert_eq!(
            (returned.version(), *returned.value(), due),
            (read.version(), *read.value(), None),
            "{arm}: the call returns its read with no signal"
        );
        assert_eq!(requests(), sent, "{arm}: no store request");
        assert_eq!(whole(), before, "{arm}: the log stays as found");
    }
}

#[test]
fn a_drained_foreign_log_without_its_pair_cannot_certify_the_current_suffix() {
    use super::super::super::device::BlockWrite;
    let session = predecessor_session().get();
    let tenure = (shard(), session);
    let foreign = (
        crate::net::ownership::Shard::new(shard().get() + 1).unwrap(),
        session,
    );
    let mine = Suffix {
        session,
        start: 4,
        certified: 4,
        end: 9,
    };
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 2,
        margin: 1,
    };
    let remove = Record::Remove {
        identity: super::super::super::recovery::delta::Identity {
            key: key(1),
            allocation: 1,
            session,
            version: 1,
        },
        cause: Cause::Evict,
    };
    let record = super::super::super::store::Key::Shard(shard());
    for logged in [tenure, foreign] {
        let (storage, records) =
            open_below_the_cut(BlockWrite::Atomic, mine, (tenure, logged), (named(), None));
        let durable = storage
            .with_suffix(|log| {
                assert_eq!(log.tenure(), Some(logged));
                log.append(1, &remove).unwrap();
                log.seal_cut();
                let (lsn, _) = take(log).unwrap();
                log.written(lsn);
                assert!(log.idle());
                assert!(log.durable() > mine.certified && log.durable() <= mine.end);
                if logged == foreign {
                    log.drop_pair();
                }
                log.durable()
            })
            .unwrap();
        let whole = || format!("{:?}", storage.pool().capture_lock().unwrap().suffix);
        let mut possible = PossiblyNamed::new(tenure, layout(), Some(named()));
        let mut host = client(&records);
        let read = host.read::<ShardRecord>(record).unwrap();
        let own = Own::of(read.value());
        assert_eq!(read.value().ancestry.as_slice(), &[mine]);
        let requests = || records.0.borrow().requests(&record);
        let (before, sent) = (whole(), requests());
        let (returned, due) = suffix_step_under_refused_bounds(
            &mut host,
            &mut possible,
            (read.clone(), own),
            &storage,
            bounds,
        );
        let returned = returned.unwrap();
        if logged == tenure {
            assert!(due.is_some());
            assert_eq!(requests(), sent + 1);
            assert!(returned.version() > read.version());
            assert_eq!(
                returned.value().ancestry.as_slice(),
                &[Suffix {
                    certified: durable,
                    ..mine
                }]
            );
            assert_eq!(
                storage.with_suffix(|log| log.recorded().certified),
                Ok(durable)
            );
        } else {
            assert_eq!(
                (returned.version(), returned.value(), due),
                (read.version(), read.value(), None)
            );
            assert_eq!(requests(), sent);
            assert_eq!(whole(), before);
            let (returned, opened) = open_suffix_under_refused_bounds(
                &mut host,
                &mut possible,
                (read.clone(), own),
                (&storage, &[]),
                bounds,
            )
            .0
            .unwrap();
            assert_eq!(
                (returned.version(), returned.value(), opened),
                (read.version(), read.value(), false)
            );
            assert_eq!(requests(), sent);
            assert_eq!(whole(), before);
        }
    }
}

#[test]
fn a_held_store_step_over_an_unsettled_set_clears_the_flag_and_keeps_the_capacity() {
    use super::super::super::checkpoint::settled_floor;
    use super::super::super::device::BlockWrite;
    let session = predecessor_session().get();
    let mine = Suffix {
        session,
        start: 4,
        certified: 4,
        end: 9,
    };
    let slots = layout().entries as usize + 1;
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 2,
        margin: 1,
    };
    for (write, settled) in [BlockWrite::Atomic, BlockWrite::Sealed]
        .into_iter()
        .flat_map(|write| [(write, false), (write, true)])
    {
        let arm = format!("{write:?}, settled {settled}");
        let (storage, records) = open_below_the_cut(
            write,
            mine,
            ((shard(), session), (shard(), session)),
            (named(), None),
        );
        let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
        if !settled {
            let _ = possible.submit(Some(named().slot + 1));
        }
        let mut host = client(&records);
        let shard_key = super::super::super::store::Key::Shard(shard());
        let read = host.read::<ShardRecord>(shard_key).unwrap();
        let own = Own::of(read.value());
        assert_eq!(
            settled_floor(&possible, read.value()).is_some(),
            settled,
            "{arm}: premise"
        );
        let state = || {
            storage
                .with_suffix(|log| (log.past_entry_cap(0, slots), log.capacity()))
                .unwrap()
        };
        let requests = || records.0.borrow().requests(&shard_key);
        let (before, sent) = (state(), requests());
        assert!(before.0, "{arm}: premise: the inherited flag");
        let (stepped, due) = suffix_step_under_refused_bounds(
            &mut host,
            &mut possible,
            (read.clone(), own),
            &storage,
            bounds,
        );
        let stepped = stepped.unwrap_or_else(|refused| panic!("{arm}: {refused:?}"));
        assert_eq!(
            (stepped.version(), *stepped.value()),
            (read.version(), *read.value()),
            "{arm}: the step returns its read"
        );
        assert_eq!(due, Some(SuffixDue::default()), "{arm}: the clear signal");
        assert_eq!(requests(), sent, "{arm}: no store request");
        let raised = if settled { before.1 + 4 } else { before.1 };
        assert_eq!(
            state(),
            (false, raised),
            "{arm}: the flag clears, and the capacity rises only over a settled set"
        );
    }
}

#[test]
fn a_store_step_over_a_read_of_another_owners_target_leaves_the_flag_and_the_capacity() {
    use super::super::super::checkpoint::WriteRefused;
    use super::super::super::device::BlockWrite;
    use crate::failover::records::Host;
    let session = predecessor_session().get();
    let mine = Suffix {
        session,
        start: 4,
        certified: 4,
        end: 9,
    };
    let slots = layout().entries as usize + 1;
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let (storage, records) = open_below_the_cut(
            write,
            mine,
            ((shard(), session), (shard(), session)),
            (named(), None),
        );
        let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
        let mut host = client(&records);
        let shard_key = super::super::super::store::Key::Shard(shard());
        let read = host.read::<ShardRecord>(shard_key).unwrap();
        let own = Own::of(read.value());
        let other = Own {
            owner: Host::new(own.owner.get() + 1).unwrap(),
            ..own
        };
        let bounds = SuffixBounds {
            limits: SUFFIX_LIMITS,
            step: 2,
            margin: 1,
        };
        let state = || {
            storage
                .with_suffix(|log| (log.past_entry_cap(0, slots), log.capacity(), log.recorded()))
                .unwrap()
        };
        let requests = || records.0.borrow().requests(&shard_key);
        let (before, sent) = (state(), requests());
        assert!(
            before.0,
            "premise: the inherited flag bounds the replay by the slots"
        );
        let (quiet, due) = suffix_step_under_refused_bounds(
            &mut host,
            &mut possible,
            (read.clone(), other),
            &storage,
            bounds,
        );
        assert!(quiet.is_ok() && due.is_none(), "{write:?}: no write is due");
        assert_eq!(state(), before, "{write:?}: the flag and the capacity stay");
        assert_eq!(requests(), sent, "{write:?}: no store request");
        let remove = Record::Remove {
            identity: super::super::super::recovery::delta::Identity {
                key: key(1),
                allocation: 1,
                session,
                version: 1,
            },
            cause: Cause::Evict,
        };
        storage
            .with_suffix(|log| {
                log.append(1, &remove).unwrap();
                log.seal_cut();
                let (lsn, _) = take(log).unwrap();
                log.written(lsn);
                assert!(
                    log.durable() > mine.certified,
                    "premise: a certification is due"
                );
            })
            .unwrap();
        let (refused, due) = suffix_step_under_refused_bounds(
            &mut host,
            &mut possible,
            (read.clone(), other),
            &storage,
            bounds,
        );
        assert_eq!(refused.map(|_| ()), Err(WriteRefused::Tenure), "{write:?}");
        assert_eq!(due, None, "{write:?}: the refused step returns no signal");
        assert_eq!(state(), before, "{write:?}: the flag and the capacity stay");
        assert_eq!(requests(), sent, "{write:?}: no store request");
        let (stepped, _) = suffix_step_under_refused_bounds(
            &mut host,
            &mut possible,
            (read, own),
            &storage,
            bounds,
        );
        assert!(stepped.is_ok(), "{write:?}: the control steps");
        let after = state();
        assert!(!after.0, "{write:?}: the control clears the flag");
        assert_eq!(
            after.1,
            4 + before.1,
            "{write:?}: the control raises the capacity to floor 4"
        );
        assert_ne!(requests(), sent, "{write:?}: the control certifies");

        let region = before.1;
        let full = Suffix {
            end: region,
            ..mine
        };
        let (storage, records) = open_below_the_cut(
            write,
            full,
            ((shard(), session), (shard(), session)),
            (named(), None),
        );
        let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
        let mut host = client(&records);
        let read = host.read::<ShardRecord>(shard_key).unwrap();
        let wide = SuffixBounds {
            limits: SUFFIX_LIMITS,
            step: region,
            margin: region,
        };
        let state = || {
            storage
                .with_suffix(|log| (log.past_entry_cap(0, slots), log.capacity(), log.recorded()))
                .unwrap()
        };
        let requests = || records.0.borrow().requests(&shard_key);
        let (before, sent) = (state(), requests());
        assert_eq!(
            (before.1, before.2),
            (region, full),
            "{write:?}: premise: the reserved end stands at the capacity"
        );
        let (quiet, due) = suffix_step_under_refused_bounds(
            &mut host,
            &mut possible,
            (read.clone(), other),
            &storage,
            wide,
        );
        assert!(
            quiet.is_ok() && due.is_none(),
            "{write:?}: no write is due at the capacity that stays: {quiet:?}"
        );
        assert_eq!(state(), before, "{write:?}: the flag and the capacity stay");
        assert_eq!(requests(), sent, "{write:?}: no store request");
        let (stepped, _) =
            suffix_step_under_refused_bounds(&mut host, &mut possible, (read, own), &storage, wide);
        let stepped = stepped.expect("the held target reserves");
        let raised = Suffix {
            end: region + 4,
            ..full
        };
        assert_eq!(
            stepped.value().ancestry.as_slice(),
            [raised],
            "{write:?}: the held target's step records the extension to the raised capacity"
        );
        assert_eq!(
            state(),
            (false, region + 4, raised),
            "{write:?}: the same step moves the log's reserved end"
        );
        assert_eq!(requests(), sent + 1, "{write:?}: one store request");
    }
}

#[test]
fn a_store_step_whose_extension_is_due_under_a_layout_that_fails_its_floor_records_nothing() {
    use super::super::super::checkpoint::WriteRefused;
    use super::super::super::device::BlockWrite;
    let session = predecessor_session().get();
    let mine = Suffix {
        session,
        start: 4,
        certified: 4,
        end: 9,
    };
    let unfloored = Layout {
        entries: layout().entries + 1,
        ..layout()
    };
    assert_eq!(
        (
            layout().check_floor().is_ok(),
            unfloored.check_floor().is_ok()
        ),
        (true, false)
    );
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 8,
        margin: 5,
    };
    let extended = Suffix { end: 12, ..mine };
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for (set, refused) in [(unfloored, true), (layout(), false)] {
            let (storage, records) = open_below_the_cut(
                write,
                mine,
                ((shard(), session), (shard(), session)),
                (named(), None),
            );
            let mut possible = PossiblyNamed::new((shard(), session), set, Some(named()));
            let mut host = client(&records);
            let shard_key = super::super::super::store::Key::Shard(shard());
            let read = host.read::<ShardRecord>(shard_key).unwrap();
            let own = Own::of(read.value());
            let sent = records.0.borrow().requests(&shard_key);
            let (stepped, due) =
                suffix_step(&mut host, &mut possible, (read, own), &storage, bounds);
            let stepped = stepped.map(|read| read.value().ancestry.as_slice().to_vec());
            let after = (
                storage.with_suffix(|log| log.recorded()).unwrap(),
                records.0.borrow().requests(&shard_key) - sent,
            );
            assert_eq!(
                due.is_some(),
                !refused,
                "{write:?} {refused}: the held step's signals, and none where it refuses before it samples the log"
            );
            if refused {
                assert_eq!(stepped, Err(WriteRefused::Layout), "{write:?}");
                assert_eq!(after, (mine, 0), "{write:?}: no request, the reserved end");
            } else {
                assert_eq!(stepped, Ok(vec![extended]), "{write:?}: the control");
                assert_eq!(after, (extended, 1), "{write:?}: the control's request");
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Flags {
    inherited: bool,
    at_cap: bool,
    past_cap: bool,
    capacity: u64,
    recorded: Suffix,
}

#[test]
fn a_store_step_over_a_storage_or_a_log_of_another_pair_returns_its_read_with_no_signal() {
    use super::super::super::device::BlockWrite;
    use super::super::super::store::Key;
    let session = predecessor_session().get();
    let other = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    let mine = Suffix {
        session,
        start: 4,
        certified: 4,
        end: 9,
    };
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 6,
        margin: 21,
    };
    let entries = u64::from(layout().entries);
    let keys = [Key::Shard(shard()), Key::Shard(other)];
    let remove = Record::Remove {
        identity: super::super::super::recovery::delta::Identity {
            key: key(1),
            allocation: 1,
            session,
            version: 1,
        },
        cause: Cause::Evict,
    };
    let (tenure, later) = ((shard(), session), (shard(), session + 2));
    let generation = (shard(), session + (1 << 32));
    assert_eq!(
        generation.1 as u32, session as u32,
        "premise: equal low 32 bits"
    );
    let pairs = [
        (tenure, (other, session)),
        ((other, session), tenure),
        ((other, session), (other, session)),
        (tenure, later),
        (later, tenure),
        (tenure, (shard(), session - 2)),
        ((shard(), session - 2), tenure),
        (tenure, generation),
        (generation, tenure),
        (tenure, tenure),
    ];
    for ((write, (attached, logged), seeded), (source, committed, derived)) in
        [BlockWrite::Atomic, BlockWrite::Sealed]
            .into_iter()
            .flat_map(|write| pairs.map(|pair| (write, pair)))
            .flat_map(|(write, pair)| [true, false].map(|seeded| (write, pair, seeded)))
            .flat_map(|arm| committed_arms(session).map(|committed| (arm, committed)))
    {
        let arm = format!(
            "{write:?}: the storage of {attached:?}, the log of {logged:?}, inherited {seeded}, a record of {source}, derived {derived}"
        );
        let (storage, records) = open_below_the_cut(write, mine, (attached, logged), committed);
        storage.with_suffix(|log| log.inherits(seeded)).unwrap();
        let mut host = client(&records);
        let read = host.read::<ShardRecord>(keys[0]).unwrap();
        let second = ShardRecord {
            shard: other,
            ..*read.value()
        };
        host.create_shard(second).unwrap();
        let own = Own::of(read.value());
        let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
        storage
            .with_suffix(|log| {
                log.append(1, &remove).unwrap();
                log.seal_cut();
                let (lsn, _) = take(log).unwrap();
                log.written(lsn);
                assert!(
                    log.durable() > mine.certified
                        && log.needs_extension(bounds.margin)
                        && log.handoff_due(bounds.margin),
                    "{arm}: premise: a certification, an extension and the handoff are due"
                );
            })
            .unwrap();
        let state = || {
            storage
                .with_suffix(|log| Flags {
                    inherited: log.past_entry_cap(0, entries as usize + 1),
                    at_cap: log.past_entry_cap(entries, 0),
                    past_cap: log.past_entry_cap(entries + 1, 0),
                    capacity: log.capacity(),
                    recorded: log.recorded(),
                })
                .unwrap()
        };
        let stored = || keys.map(|key| records.0.borrow().current(&key).cloned());
        let requests = || keys.map(|key| records.0.borrow().requests(&key));
        let (before, held) = (state(), stored());
        let sent = requests();
        let recorded = Suffix {
            session: logged.1,
            ..mine
        };
        let premise = Flags {
            inherited: seeded,
            at_cap: false,
            past_cap: true,
            capacity: 22,
            recorded,
        };
        assert_eq!(
            before, premise,
            "{arm}: premise: the seeded flag, at the layout's entry cap and the capacity of floor 0"
        );
        let (stepped, due) = suffix_step(
            &mut host,
            &mut possible,
            (read.clone(), own),
            &storage,
            bounds,
        );
        let stepped = stepped.unwrap_or_else(|refused| panic!("{arm}: {refused:?}"));
        if (attached, logged) == (tenure, tenure) {
            let committed_suffix = Suffix {
                certified: 5,
                end: 11,
                ..mine
            };
            let (_, earlier) = committed;
            let chain = Vec::from_iter(earlier.into_iter().chain([committed_suffix]));
            assert_eq!(stepped.value().ancestry.as_slice(), chain, "{arm}");
            let signals = SuffixDue {
                handoff: true,
                publication: false,
            };
            assert_eq!(due, Some(signals), "{arm}: the control samples the handoff");
            assert_eq!(
                requests(),
                [sent[0] + 1, sent[1]],
                "{arm}: one write of both ends"
            );
            let floor = earlier.map_or(4, |earlier| earlier.start);
            let after = Flags {
                inherited: derived,
                capacity: 22 + floor,
                recorded: committed_suffix,
                ..premise
            };
            assert_eq!(state(), after, "{arm}");
            continue;
        }
        assert_eq!(
            (stepped.version(), *stepped.value()),
            (read.version(), *read.value()),
            "{arm}: the step returns its read"
        );
        assert_eq!(due, None, "{arm}: no signal");
        assert_eq!(requests(), sent, "{arm}: no store request");
        assert_eq!(stored(), held, "{arm}: both shards' records stay");
        assert_eq!(state(), before, "{arm}: the log stays");
    }
}

#[test]
fn a_store_step_over_a_log_that_never_opened_samples_it_only_on_a_storage_of_the_sets_pair() {
    use super::super::super::device::BlockWrite;
    let session = predecessor_session().get();
    let other = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 2,
        margin: 21,
    };
    let slots = layout().entries as usize + 1;
    let record = super::super::super::store::Key::Shard(shard());
    let (atomic, sealed) = (Some(BlockWrite::Atomic), Some(BlockWrite::Sealed));
    let (tenure, later) = ((shard(), session), (shard(), session + 2));
    let earlier = (shard(), session - 2);
    let arms = [
        (atomic, Some((other, session))),
        (sealed, Some((other, session))),
        (atomic, Some(later)),
        (sealed, Some(later)),
        (atomic, Some(earlier)),
        (sealed, Some(earlier)),
        (atomic, None),
        (sealed, None),
        (None, Some(tenure)),
        (None, None),
        (atomic, Some(tenure)),
        (sealed, Some(tenure)),
    ];
    for (verdict, pair) in arms {
        let arm = format!("the verdict {verdict:?}, the pair of {pair:?}");
        let storage = storage(1);
        if let Some(pair) = pair {
            storage.set_attached_pair(pair).unwrap();
        }
        // Each arm binds the set's layout, so the pair and the verdict alone decide what the step does.
        storage.set_attached_layout(layout()).unwrap();
        if let Some(write) = verdict {
            storage.set_block_write(write).unwrap();
        }
        let matching = verdict.is_some() && pair == Some(tenure);
        assert_eq!(
            storage.attached_pair() == Some(tenure),
            matching,
            "{arm}: premise"
        );
        assert_eq!(
            storage.with_suffix_attached(|log, attachment| (log.block_write(), attachment)),
            Ok((BlockWrite::Atomic, verdict.map(|write| (write, pair)))),
            "{arm}: the closure reads the unused log's packer as it stood, and the attachment reads `None` while the verdict does"
        );
        assert_eq!(
            storage.with_suffix(|log| log.block_write()),
            Ok(verdict.unwrap_or(BlockWrite::Atomic)),
            "{arm}: under `with_suffix` the unused log packs under the verdict"
        );
        let (records, mut possible) = named_store();
        let mut host = client(&records);
        let read = host.read::<ShardRecord>(record).unwrap();
        let own = Own::of(read.value());
        storage.with_suffix(|log| log.inherits(true)).unwrap();
        let state = || {
            let capture = storage.pool().capture_lock().unwrap();
            let log = &capture.suffix;
            let ends = (log.capacity(), log.recorded());
            (log.tenure(), log.block_write(), log.required(), ends)
        };
        let requests = || records.0.borrow().requests(&record);
        let (before, sent) = (state(), requests());
        let packer = verdict.unwrap_or(BlockWrite::Atomic);
        assert_eq!(
            before,
            (None, packer, false, (0, Suffix::default())),
            "{arm}: premise: never opened, unrequired, packing under the verdict"
        );
        if matching {
            let other = Own {
                owner: crate::failover::records::Host::new(own.owner.get() + 1).unwrap(),
                ..own
            };
            let whole = || format!("{:?}", storage.pool().capture_lock().unwrap().suffix);
            let (unchanged, set) = (whole(), format!("{possible:?}"));
            let (unheld, due) = suffix_step_under_refused_bounds(
                &mut host,
                &mut possible,
                (read.clone(), other),
                &storage,
                bounds,
            );
            let unheld = unheld.unwrap_or_else(|refused| panic!("{arm}: {refused:?}"));
            assert_eq!(
                (unheld.version(), *unheld.value()),
                (read.version(), *read.value()),
                "{arm}: the step under another owner's target returns its read"
            );
            assert_eq!(
                due, None,
                "{arm}: no signal for a read the set does not hold"
            );
            assert_eq!(requests(), sent, "{arm}: the unheld step sends no request");
            assert_eq!(
                state(),
                before,
                "{arm}: the pair, the verdict, the required flag, the capacity and the ends stay"
            );
            assert_eq!(whole(), unchanged, "{arm}: the log and its flag stay");
            assert_eq!(format!("{possible:?}"), set, "{arm}: the set stays");
        }
        let (stepped, due) = suffix_step_under_refused_bounds(
            &mut host,
            &mut possible,
            (read.clone(), own),
            &storage,
            bounds,
        );
        let stepped = stepped.unwrap_or_else(|refused| panic!("{arm}: {refused:?}"));
        assert_eq!(
            (stepped.version(), *stepped.value()),
            (read.version(), *read.value()),
            "{arm}: the step returns its read"
        );
        assert_eq!(requests(), sent, "{arm}: no store request");
        assert_eq!(
            state(),
            before,
            "{arm}: the verdict, the required flag, the capacity and the ends stay"
        );
        record_changes(&storage, session, &layout());
        let inherited = storage.with_suffix(|log| log.past_entry_cap(0, slots));
        let inherited = inherited.unwrap();
        assert_eq!(
            (due, inherited),
            (matching.then(SuffixDue::default), !matching),
            "{arm}: the signals and whether the log stays inherited"
        );
    }
}

/// A store step sets an unused log's packer to the storage's verdict only behind its test of the pair. On a
/// storage attached under another shard, a later or an earlier session, or no pair, each with the `Sealed` verdict,
/// the step returns its read with no signal and no store request, and the unused log packs as it did, under the
/// default `Atomic` encoding. The control runs the step on a storage of the set's pair: the log then packs under
/// `Sealed`, and the step returns the clear signal.
#[test]
fn a_store_step_refused_for_its_pair_leaves_an_unused_logs_packer_as_it_found_it() {
    use super::super::super::device::BlockWrite;
    let session = predecessor_session().get();
    let other = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    let tenure = (shard(), session);
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 2,
        margin: 21,
    };
    let record = super::super::super::store::Key::Shard(shard());
    let pairs = [
        Some((other, session)),
        Some((shard(), session + 2)),
        Some((shard(), session - 2)),
        None,
        Some(tenure),
    ];
    for pair in pairs {
        let arm = format!("the storage's pair {pair:?}");
        let storage = storage(1);
        if let Some(pair) = pair {
            storage.set_attached_pair(pair).unwrap();
        }
        // Each arm binds the set's layout, so the pair alone decides what the step does.
        storage.set_attached_layout(layout()).unwrap();
        storage.set_block_write(BlockWrite::Sealed).unwrap();
        // The capture mutex's own guard reads the log with no change of its packer.
        let state = || {
            let capture = storage.pool().capture_lock().unwrap();
            let log = &capture.suffix;
            (log.tenure(), log.block_write(), log.recorded())
        };
        let before = state();
        assert_eq!(
            before,
            (None, BlockWrite::Atomic, Suffix::default()),
            "{arm}: premise: an unused log under the default encoding"
        );
        let (records, mut possible) = named_store();
        let mut host = client(&records);
        let read = host.read::<ShardRecord>(record).unwrap();
        let own = Own::of(read.value());
        let sent = records.0.borrow().requests(&record);
        let (stepped, due) = suffix_step_under_refused_bounds(
            &mut host,
            &mut possible,
            (read.clone(), own),
            &storage,
            bounds,
        );
        let stepped = stepped.unwrap_or_else(|refused| panic!("{arm}: {refused:?}"));
        assert_eq!(
            (stepped.version(), *stepped.value()),
            (read.version(), *read.value()),
            "{arm}: the step returns its read"
        );
        assert_eq!(
            records.0.borrow().requests(&record),
            sent,
            "{arm}: no store request"
        );
        if pair == Some(tenure) {
            assert_eq!(
                (state(), due),
                (
                    (None, BlockWrite::Sealed, Suffix::default()),
                    Some(SuffixDue::default())
                ),
                "{arm}: the control: the step of the storage's own pair sets the packer and samples the log"
            );
        } else {
            assert_eq!(
                (state(), due),
                (before, None),
                "{arm}: the refused step leaves the log, its packer included, and returns no signal"
            );
        }
    }
}

/// A store step that finds the capture mutex held samples nothing: it returns its read with no store write and no
/// signal and counts the one lost sample, where the next step over the same log samples it and returns the due
/// handoff. A log that never opened is sampled, and its step returns the clear signal.
#[test]
fn a_store_step_that_finds_the_capture_mutex_held_returns_no_signal() {
    let storage = atomic(storage(1));
    let (records, mut possible) = named_store();
    let mut host = client(&records);
    let record = super::super::super::store::Key::Shard(shard());
    let read = host.read::<ShardRecord>(record).unwrap();
    let own = Own::of(read.value());
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 2,
        margin: 21,
    };
    let (unopened, due) =
        suffix_step_under_refused_bounds(&mut host, &mut possible, (read, own), &storage, bounds);
    let read = unopened.unwrap();
    assert_eq!(due, Some(SuffixDue::default()), "a sampled closed log");
    let (read, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        (&storage, &[]),
        bounds,
    )
    .0
    .unwrap();
    assert!(opened);
    let remove = Record::Remove {
        identity: super::super::super::recovery::delta::Identity {
            key: key(1),
            allocation: 1,
            session: predecessor_session().get(),
            version: 1,
        },
        cause: Cause::Evict,
    };
    storage
        .with_suffix(|log| {
            log.append(1, &remove).unwrap();
            log.seal_cut();
            let (lsn, _) = take(log).unwrap();
            log.written(lsn);
        })
        .unwrap();
    let commits = || records.0.borrow().commit_count(&record);
    let (version, before) = (read.version(), commits());
    let held = storage.pool().capture_lock().unwrap();
    let mut lost = LostTries::default();
    let (stepped, due) = super::super::super::checkpoint::suffix_step_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        &storage,
        bounds,
        &mut lost,
    );
    drop(held);
    let read = stepped.expect("a step that samples nothing refuses nothing");
    assert_eq!((read.version(), commits()), (version, before));
    assert_eq!(due, None, "a step that sampled nothing returns no signal");
    let sample = LostTries {
        sample: 1,
        ..LostTries::default()
    };
    assert_eq!(lost, sample, "the step counts its lost sample alone");
    assert_eq!(
        storage.capture_lost(),
        0,
        "the lane's lost sample raises nothing of the pool's count"
    );
    let (_, due) =
        suffix_step_under_refused_bounds(&mut host, &mut possible, (read, own), &storage, bounds);
    assert_eq!(
        due,
        Some(SuffixDue {
            handoff: true,
            publication: false
        }),
        "head 1 lies within the margin 21 of start + J = 22"
    );
}

/// While a Publish of unknown outcome keeps a second slot possibly named, the floor is unsettled, so open_suffix over
/// the tenure's committed suffix writes nothing and leaves the log closed; a write of the tenure's own that settles
/// the set lets it open.
#[test]
fn open_suffix_leaves_the_log_closed_while_another_slot_stays_possibly_named() {
    use super::super::super::checkpoint::tests::published_over;
    use super::super::super::checkpoint::{
        WriteRefused, confirm, reserve_unbound, settled_floor, suffix_start,
    };
    use super::super::super::store::StoreError;
    let storage = atomic(storage(1));
    let (records, mut possible) = named_store();
    let mut host = client(&records);
    let record = super::super::super::store::Key::Shard(shard());
    let read = host.read::<ShardRecord>(record).unwrap();
    let own = Own::of(read.value());
    let session = predecessor_session().get();
    let bounds = SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 2,
        margin: 1,
    };
    // The store holds the tenure's reservation before `open_suffix` opens the log over it.
    let start = suffix_start(read.value());
    let reserved = Suffix {
        session,
        start,
        certified: start,
        end: start + bounds.step,
    };
    let read = reserve_unbound(&mut host, &mut possible, (&read, own), reserved).unwrap();
    assert_eq!(read.value().ancestry.as_slice(), [reserved]);
    assert_eq!(storage.with_suffix(|log| log.recorded().session), Ok(0));
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(&storage);
    let proof = storage.cut_intact((shard(), session), counter).unwrap();
    records.schedule(Arm::Hold);
    assert_eq!(
        published_over(
            (&mut host, &mut possible),
            (&read, own, Some(named())),
            (&proof, storage.capture_epoch()),
            &entries,
        )
        .map(|_| ()),
        Err(WriteRefused::Store(StoreError::Unknown))
    );
    let read = host.read::<ShardRecord>(record).unwrap();
    assert_eq!(settled_floor(&possible, read.value()), None);
    let version = read.version();
    let (read, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        (&storage, &[]),
        bounds,
    )
    .0
    .unwrap();
    assert!(!opened, "an unsettled floor leaves the log closed");
    assert_eq!(read.version(), version, "and writes nothing");
    assert_eq!(storage.with_suffix(|log| log.is_open()), Ok(false));
    let read = confirm(&mut host, &mut possible, &read, own).unwrap();
    let (_, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        (&storage, &[]),
        bounds,
    )
    .0
    .unwrap();
    assert!(opened, "the confirm settled the set");
    records.release();
}

/// A fill the publication's verdict refuses `Expired`, and an invalidation whose cutoff reads closed inside its
/// bracket, are refused before the suffix append: the open suffix records nothing and no tail rises.
#[test]
fn a_change_another_check_refuses_records_nothing_in_the_open_suffix() {
    use super::super::super::publish_tests::{TRIES, budget};
    use super::super::super::remove::INTERPOSE_BEFORE_CUTOFF;
    const SECOND: u64 = 1_000_000_000;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    settle(&storage, &mut dev.volume, &dev.control);
    let pool = storage.pool();
    let words = || {
        (
            pool.suffix_tail.load(std::sync::atomic::Ordering::Relaxed),
            storage.with_suffix(|log| (log.head(), log.idle(), log.durable())),
        )
    };
    let before = words();
    let fill =
        super::super::super::publication_tests::filled(&storage, &mut dev, &key(2), &[2; 40]);
    storage.platform.ticks(&[Some(11 * SECOND)]);
    assert_eq!(
        fill.publish(&mut dev.volume, 10 * SECOND, TRIES, &mut budget())
            .err(),
        Some(FillPublishError::Expired)
    );
    assert_eq!(words(), before, "an expired fill records nothing");
    INTERPOSE_BEFORE_CUTOFF.with(|hook| {
        hook.set(Some(|flag| {
            flag.store(true, std::sync::atomic::Ordering::SeqCst)
        }));
    });
    let mut budget = WorkBudget::new(1 << 20);
    assert_eq!(
        storage.invalidate(&key(1), 4, &mut budget).err(),
        Some(super::super::super::InvalidateError::Closed)
    );
    assert_eq!(
        words(),
        before,
        "an invalidation closed at its cutoff records nothing"
    );
}

/// A sealed block whose prefix unit lies outside the metadata area ends the metadata `MetadataFailed` at once, whatever
/// `metadata_retries` allows, with nothing submitted and the journal cell empty, which closes admission. The cold
/// volume admits the layout its attach bound alone, over its own metadata units, so the delta writer refuses the
/// log's layout before it takes the block: the recovery I/O share takes no charge.
#[test]
fn a_delta_block_the_area_cannot_hold_ends_the_metadata_whatever_the_retries() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    dev.volume.metadata.retries = u32::MAX;
    // A layout whose delta region starts past the test area's units.
    let beyond = Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + 1000 + 4,
        slots: 1,
        slot_units: 1000,
        ..layout()
    };
    assert!(
        !dev.volume.admits_layout(&beyond),
        "premise: the layout's units pass the volume's metadata units"
    );
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end: 4,
    };
    let open = (SUFFIX_LIMITS, &beyond);
    let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), open, own, 0));
    assert_eq!(opened, Ok(true));
    let unspent = dev.volume.recovery_io_peak();
    assert_eq!(
        unspent.0, 0,
        "premise: no window of the share holds a charge, so a block's take raises its peak"
    );
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    for _ in 0..8 {
        if dev.volume.metadata_outcome() != MetadataOutcome::Open {
            break;
        }
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        dev.volume.metadata_outcome(),
        MetadataOutcome::MetadataFailed
    );
    assert_eq!(
        dev.volume.recovery_io_peak(),
        unspent,
        "the layout's refusal precedes the block's take"
    );
    let region = beyond.units - crate::storage::recovery::delta::blocks(&beyond)..beyond.units;
    assert_eq!(region, 1009..1013, "premise: the layout's delta units");
    let beyond_units = (submitted(&dev.control, Operation::Write).into_iter())
        .filter(|&(_, start)| region.contains(&(start / IO_UNIT as u64)))
        .count();
    assert_eq!(
        beyond_units, 0,
        "no block was submitted to the layout's delta region"
    );
    assert!(dev.volume.metadata.commands[JOURNAL].is_none());
    assert!(storage.is_closed(), "the failed suffix closes admission");
}

#[test]
fn a_taken_delta_block_the_area_qualifies_no_write_of_ends_the_metadata_whatever_the_retries() {
    use super::super::super::recovery::delta::Identity;
    use super::super::super::volume_fixture::Unit;
    use super::super::bootstrap_tests::{prefix_units_at, storage_at};
    const UNIT: u32 = 12_288;
    let _unit = Unit::hold(UNIT);
    let storage = storage_at(UNIT);
    storage.platform.ticks(&[Some(1)]);
    let buffers = arena_with(4, 9);
    let admitted = Layout {
        units: prefix_units_at(UNIT),
        slots: 3,
        slot_units: 2,
        entries: crate::failover::records::UNIT_ENTRIES as u32,
    };
    let mut dev = cold_under(&storage, &buffers, admitted);
    dev.volume.metadata.retries = u32::MAX;
    assert!(
        dev.volume.admits_layout(&admitted),
        "premise: the attach bound the layout over the volume's metadata units"
    );
    let region =
        admitted.units - crate::storage::recovery::delta::blocks(&admitted)..admitted.units;
    assert_eq!(region, 15..18, "premise: the layout's delta units");
    let area = &dev.volume.metadata.area;
    let block = region.start * IO_UNIT as u64 / u64::from(UNIT);
    assert!(
        area.range(block).is_some() && region.clone().all(|unit| area.unit_range(unit).is_none()),
        "premise: the area qualifies its own block over the delta region and no unit of it"
    );
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end: 3,
    };
    let open = (SUFFIX_LIMITS, &admitted);
    let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), open, own, 0));
    assert_eq!(opened, Ok(true));
    let unspent = dev.volume.recovery_io_peak();
    assert_eq!(
        unspent.0, 0,
        "premise: no window of the share holds a charge, so a block's take raises its peak"
    );
    let remove = Record::Remove {
        identity: Identity {
            key: key(1),
            allocation: 1,
            session: predecessor_session().get(),
            version: 1,
        },
        cause: Cause::Evict,
    };
    let recorded = storage.with_suffix(|log| log.append(1, &remove).is_ok());
    assert_eq!(recorded, Ok(true), "premise: the open log takes the record");
    dev.control.clear_capture();
    let mut ticks = 0;
    while dev.volume.metadata_outcome() == MetadataOutcome::Open && ticks < 8 {
        tick(&mut dev.volume, &dev.control);
        ticks += 1;
    }
    assert_eq!(
        dev.volume.metadata_outcome(),
        MetadataOutcome::MetadataFailed
    );
    assert_eq!(
        dev.volume.recovery_io_peak(),
        (IO_UNIT as u64, 0),
        "the block was taken once, ahead of its unit's range"
    );
    let delta_writes = (submitted(&dev.control, Operation::Write).into_iter())
        .filter(|&(_, start)| region.contains(&(start / IO_UNIT as u64)))
        .count();
    assert_eq!(
        delta_writes, 0,
        "no block was submitted to the delta region"
    );
    assert!(dev.volume.metadata.commands[JOURNAL].is_none());
    let queued = storage.pool().capture_lock().unwrap().suffix.pending();
    assert!(queued, "the log keeps the block with no write outstanding");
    assert!(storage.is_closed(), "the failed suffix closes admission");
}

thread_local! {
    /// The barrier a retirement hook shares with its pool-gate holder. Per thread, so tests running in parallel
    /// never share one.
    pub(super) static RETIREMENT_BARRIER: std::cell::RefCell<Option<std::sync::Arc<std::sync::Barrier>>> =
        const { std::cell::RefCell::new(None) };
}

/// Holds the pool gate on another thread from this thread's next retirement, after the commit's removal record was
/// appended under the gate, until the third wait on [`RETIREMENT_BARRIER`], so the retirement parks.
pub(super) fn hold_pool_gate_from_the_retirement(
    storage: &'static Storage<TestPlatform>,
) -> std::thread::JoinHandle<()> {
    use super::super::super::lease::INTERPOSE_BEFORE_TERMINAL_CLOSE;
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    RETIREMENT_BARRIER.with(|cell| *cell.borrow_mut() = Some(std::sync::Arc::clone(&barrier)));
    let holder = std::thread::spawn(move || {
        barrier.wait();
        let guard = storage.live_pool().unwrap().lock().unwrap();
        barrier.wait();
        barrier.wait();
        drop(guard);
    });
    INTERPOSE_BEFORE_TERMINAL_CLOSE.with(|hook| {
        hook.set(Some(|_| {
            let barrier = RETIREMENT_BARRIER.with(|cell| cell.borrow().clone().unwrap());
            barrier.wait();
            barrier.wait();
        }))
    });
    holder
}

/// What one eviction history over an open suffix saw: the in-flight count, units and pending flag once the
/// eviction's mark applied, and the domain's members after the maintenance calls that followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EvictionSeen {
    in_flight: (usize, u64, bool),
    members_after: usize,
}

/// Two one-unit objects published and their blocks persisted, with `low_units` at `low`, then one eviction whose
/// REMOVE block stays unwritten. With `parked`, another thread holds the pool gate from the commit on, so the
/// retirement parks and the mark stays pending. Certification and service run, behind which the slot awaits its
/// block: with its anchor where the gate recorded the eviction, and with nothing counted where it parked. A
/// selection hold that chooses nothing applies any pending mark, and eight maintenance calls follow with no tick.
fn eviction_awaiting_its_block(parked: bool, low: u64) -> EvictionSeen {
    use super::super::super::allocation::RetireOutcome;
    use super::super::super::evict::Commit;
    use super::super::super::evict_tests::generous;
    use super::super::super::word;
    let marks = super::super::config::VolumeWatermarks {
        low_units: low,
        min_free_slots: 1,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storage: &'static Storage<TestPlatform> =
        Box::leak(Box::new(super::sim_tests::storage_with(1, Some(marks))));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(storage, &buffers, 16);
    for n in 1..=2 {
        drop(publish(storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    settle(storage, &mut dev.volume, &dev.control);
    serve(storage);
    let holder = parked.then(|| hold_pool_gate_from_the_retirement(storage));
    let report = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    if let Some(holder) = holder {
        RETIREMENT_BARRIER
            .with(|cell| cell.borrow().clone().unwrap())
            .wait();
        holder.join().unwrap();
    }
    let Some(Commit::Evicted {
        victim, retirement, ..
    }) = report.commit
    else {
        panic!("the step evicts: {report:?}");
    };
    let expected = match parked {
        true => RetireOutcome::Parked,
        false => retirement,
    };
    assert_eq!((retirement, report.mark_pending), (expected, parked));
    let slot = victim.slot_index();
    let mut awaiting = 0;
    for _ in 0..4 {
        let _ = storage.certify(&mut generous()).unwrap();
        awaiting = storage.service(&mut generous()).unwrap().awaiting_journal;
    }
    let current = storage.live_pool().unwrap().word(slot);
    assert_eq!(
        (awaiting, word::refs(current), current & word::ANCHORED != 0),
        (1, usize::from(!parked), !parked),
        "the slot awaits its block with no right"
    );
    let applied = storage.evict_step(&mut generous(), |_, _| false).unwrap();
    assert_eq!((applied.stale_marks, applied.mark_pending), (0, false));
    let domain = storage.domain_report().unwrap();
    let in_flight = (
        domain.in_flight,
        domain.in_flight_units,
        domain.pending_mark,
    );
    for _ in 0..8 {
        let _ = storage.maintain(&mut WorkBudget::new(1 << 20)).unwrap();
    }
    EvictionSeen {
        in_flight,
        members_after: storage.domain_report().unwrap().members,
    }
}

/// Two one-unit objects published over an open suffix, with their blocks persisted, on a storage that lives for the
/// process.
fn two_members(
    marks: Option<super::super::config::VolumeWatermarks>,
) -> (&'static Storage<TestPlatform>, Device<'static, 'static>) {
    let storage: &'static Storage<TestPlatform> =
        Box::leak(Box::new(super::sim_tests::storage_with(1, marks)));
    let buffers = Box::leak(Box::new(arena_with(4, 9)));
    let mut dev = tenure(storage, buffers, 16);
    for n in 1..=2 {
        drop(publish(storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    settle(storage, &mut dev.volume, &dev.control);
    serve(storage);
    (storage, dev)
}

/// Evicts one member under the pool gate, which leaves the block of its REMOVE unwritten.
fn evicted(storage: &Storage<TestPlatform>) -> super::super::super::AllocationId {
    use super::super::super::allocation::RetireOutcome;
    use super::super::super::evict::Commit;
    use super::super::super::evict_tests::generous;
    let report = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    let Some(Commit::Evicted {
        victim,
        retirement: RetireOutcome::Recorded,
        ..
    }) = report.commit
    else {
        panic!("the step evicts under the gate: {report:?}");
    };
    victim
}

/// `slot`'s state, its count and whether the anchor is counted in it.
fn standing(
    storage: &Storage<TestPlatform>,
    slot: usize,
) -> (super::super::super::tables::SlotState, usize, bool) {
    use super::super::super::word;
    let current = storage.live_pool().unwrap().word(slot);
    let anchored = current & word::ANCHORED != 0;
    (word::state(current), word::refs(current), anchored)
}

/// A slot whose eviction found the anchor alone has no visit while its block is unwritten. Behind the block one
/// visit drops the anchor and returns the slot.
#[test]
fn an_evicted_slot_has_one_visit_which_drops_its_anchor_and_returns_it() {
    use super::super::super::evict_tests::generous;
    use super::super::super::tables::SlotState;
    let (storage, mut dev) = two_members(None);
    let slot = evicted(storage).slot_index();
    for call in 0..2 {
        let _ = storage.certify(&mut generous()).unwrap();
        let waits = storage.service(&mut generous()).unwrap();
        assert_eq!(
            (waits.visited, waits.released, waits.awaiting_journal),
            (0, 0, 1),
            "call {call} ahead of the block: {waits:?}"
        );
        assert_eq!(standing(storage, slot), (SlotState::Retired, 1, true));
    }
    settle(storage, &mut dev.volume, &dev.control);
    let returns = storage.service(&mut generous()).unwrap();
    assert_eq!(
        (
            returns.visited,
            returns.released,
            returns.serviced,
            returns.awaiting_journal
        ),
        (1, 1, 1, 0),
        "{returns:?}"
    );
    assert_eq!(standing(storage, slot), (SlotState::Free, 0, false));
}

/// An expired slot keeps its visit ahead of its block: that visit drops the anchor, and the slot then waits with
/// nothing counted and returns behind the block.
#[test]
fn an_expired_slot_drops_its_anchor_ahead_of_its_block_and_returns_behind_it() {
    use super::super::super::evict::Commit;
    use super::super::super::evict_tests::generous;
    use super::super::super::tables::SlotState;
    const SECOND: u64 = 1_000_000_000;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(expiring(&storage, &mut dev, 1, 5 * SECOND));
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    storage.platform.ticks(&[Some(10 * SECOND)]);
    storage.pool().ask_sweep();
    let expired = storage.expire_step(&mut generous()).unwrap().commit;
    let Some(Commit::Evicted { victim, .. }) = expired else {
        panic!("the sweep takes the expired member: {expired:?}");
    };
    let slot = victim.slot_index();
    assert_eq!(standing(&storage, slot), (SlotState::Retired, 1, true));
    let mut released = 0;
    for _ in 0..2 {
        let _ = storage.certify(&mut generous()).unwrap();
        released += storage.service(&mut generous()).unwrap().released;
    }
    assert_eq!(released, 1, "ahead of the block");
    assert_eq!(standing(&storage, slot), (SlotState::Retired, 0, false));
    settle(&storage, &mut dev.volume, &dev.control);
    let returns = storage.service(&mut generous()).unwrap();
    assert_eq!((returns.released, returns.serviced), (0, 1), "{returns:?}");
    assert_eq!(standing(&storage, slot), (SlotState::Free, 0, false));
}

/// Under a rest of two slots, one slot that waits for its block asks for the certified end. The eviction itself asks
/// for nothing: the ask stands behind the service call that follows it, and goes with the slot's return.
#[test]
fn an_eviction_asks_for_the_certified_end_behind_the_next_service_call_and_no_sooner() {
    use super::super::super::evict_tests::generous;
    let marks = super::super::config::VolumeWatermarks {
        low_units: 8,
        min_free_slots: 3,
        retired_units: 64,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let (storage, mut dev) = two_members(Some(marks));
    let rest = crate::storage::Rest { units: 0, slots: 2 };
    storage.rest_until_certified(rest).unwrap();
    let asks = || (storage.asks_certified(), storage.awaits_certified());
    let _ = storage.service(&mut generous()).unwrap();
    assert_eq!(asks(), (false, false), "nothing is retired");
    evicted(storage);
    assert_eq!(asks(), (false, false), "ahead of the next service call");
    let _ = storage.certify(&mut generous()).unwrap();
    let waits = storage.service(&mut generous()).unwrap();
    assert_eq!((asks(), waits.awaiting_journal), ((true, true), 1));
    settle(storage, &mut dev.volume, &dev.control);
    let returns = storage.service(&mut generous()).unwrap();
    assert_eq!((asks(), returns.serviced), ((false, false), 1));
}

/// A lookup copies a member's identity under its pin. Ahead of its retain the member is evicted, the block of the
/// REMOVE persists, and certification and service run twice: the pin holds the certificate, so the slot stays
/// retired under its anchor. The lookup then retains the slot, finds the mapping gone and gives the right back, and
/// the slot returns behind the pin.
#[test]
fn a_lookup_pinned_ahead_of_an_eviction_holds_the_slot_past_its_durable_block() {
    use super::super::super::evict_tests::generous;
    use super::super::super::lookup::{INTERPOSE, Pause};
    use super::super::super::tables::SlotState;
    let (storage, mut dev) = two_members(None);
    let mut reader = storage.register().unwrap();
    let scene = std::rc::Rc::new(std::cell::RefCell::new(None));
    let leaves = scene.clone();
    let evict = move || {
        let slot = evicted(storage).slot_index();
        settle(storage, &mut dev.volume, &dev.control);
        for call in 0..2 {
            let _ = storage.certify(&mut generous()).unwrap();
            let held = storage.service(&mut generous()).unwrap();
            assert_eq!((held.released, held.serviced), (0, 0), "{call}: {held:?}");
            assert_eq!(standing(storage, slot), (SlotState::Retired, 1, true));
        }
        *leaves.borrow_mut() = Some((slot, dev));
    };
    INTERPOSE.with(|hook| hook.set(Some((Pause::Retain, Box::new(evict)))));
    // The hand takes the older member first.
    assert!(lookup(&mut reader, &key(1), 4).is_err());
    let (slot, _dev) = scene.take().expect("the lookup reached its retain");
    assert_eq!(standing(storage, slot), (SlotState::Retired, 1, true));
    let _ = storage.certify(&mut generous()).unwrap();
    let returns = storage.service(&mut generous()).unwrap();
    assert_eq!((returns.released, returns.serviced), (1, 1), "{returns:?}");
    assert_eq!(standing(storage, slot), (SlotState::Free, 0, false));
}

/// A right taken on an evicted slot behind its retirement outlives the anchor. The visit behind the durable block
/// drops the anchor, finds the right in the count and leaves the slot retired, with admission open and closed. The
/// slot returns once the right is given back.
#[test]
fn a_right_taken_behind_an_eviction_holds_the_slot_where_its_anchor_drops() {
    use super::super::super::evict_tests::generous;
    use super::super::super::lease::Credit;
    use super::super::super::tables::SlotState;
    for closed in [false, true] {
        let (storage, mut dev) = two_members(None);
        let victim = evicted(storage);
        let slot = victim.slot_index();
        // SAFETY: `victim`'s slot index was issued for this pool, and the anchor keeps its count positive.
        unsafe {
            super::super::super::acquire::reserve_lease(storage, victim, &mut WorkBudget::new(64))
        }
        .unwrap();
        let lease = super::super::super::ExtentLease::new(storage, victim, key(1), Credit::Shared);
        settle(storage, &mut dev.volume, &dev.control);
        if closed {
            storage.close();
        }
        let _ = storage.certify(&mut generous()).unwrap();
        for (call, released) in [(0, 1), (1, 0)] {
            let held = storage.service(&mut generous()).unwrap();
            assert_eq!(
                (held.released, held.serviced),
                (released, 0),
                "closed {closed}, call {call}: {held:?}"
            );
            assert_eq!(standing(storage, slot), (SlotState::Retired, 1, false));
        }
        drop(lease);
        let returns = storage.service(&mut generous()).unwrap();
        assert_eq!(returns.serviced, 1, "closed {closed}: {returns:?}");
        assert_eq!(standing(storage, slot), (SlotState::Free, 0, false));
    }
}

/// A slot held only for its journal block keeps its eviction in flight whether the retirement recorded the mark
/// under the gate or parked and left it pending, so headroom short by one unit evicts one object either way.
#[test]
fn an_eviction_awaiting_its_block_stays_in_flight_when_its_mark_applies_late() {
    let low = {
        let marks = super::super::config::VolumeWatermarks {
            low_units: 4,
            min_free_slots: 1,
            retired_units: u64::MAX,
            apart_units: u64::MAX,
            read_units: 0,
            spare_rights: 0,
        };
        let storage = super::sim_tests::storage_with(1, Some(marks));
        let buffers = arena_with(4, 9);
        let mut dev = tenure(&storage, &buffers, 16);
        for n in 1..=2 {
            drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
        }
        settle(&storage, &mut dev.volume, &dev.control);
        serve(&storage);
        storage.domain_report().unwrap().placeable_units + 1
    };
    let recorded = eviction_awaiting_its_block(false, low);
    assert_eq!(
        recorded,
        EvictionSeen {
            in_flight: (1, 1, false),
            members_after: 1
        },
        "the gate-recorded eviction"
    );
    assert_eq!(
        eviction_awaiting_its_block(true, low),
        recorded,
        "the parked eviction"
    );
}

thread_local! {
    /// The storage a commit hook looks its victim up in, and the lease that lookup took.
    static READER_SCENE: std::cell::Cell<Option<&'static Storage<TestPlatform>>> =
        const { std::cell::Cell::new(None) };
    static READER_LEASE: std::cell::RefCell<
        Option<super::super::super::lease::ExtentLease<'static, TestPlatform>>,
    > = const { std::cell::RefCell::new(None) };
}

/// The eviction of [`eviction_awaiting_its_block`] with a lease taken on the victim between selection and commit,
/// which [`READER_LEASE`] keeps. Certification and service run until the anchor is released and the lease's right
/// alone holds the victim, whose REMOVE block stays unwritten; with `parked`, a selection hold that chooses nothing
/// then applies the pending mark. Returns the storage, its device and the victim's slot.
fn eviction_a_reader_holds(
    parked: bool,
    low: u64,
) -> (
    &'static Storage<TestPlatform>,
    Device<'static, 'static>,
    usize,
) {
    use super::super::super::evict::{Commit, INTERPOSE_BEFORE_COMMIT};
    use super::super::super::evict_tests::generous;
    use super::super::super::word;
    let marks = super::super::config::VolumeWatermarks {
        low_units: low,
        min_free_slots: 1,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storage: &'static Storage<TestPlatform> =
        Box::leak(Box::new(super::sim_tests::storage_with(1, Some(marks))));
    let buffers = Box::leak(Box::new(arena_with(4, 9)));
    let mut dev = tenure(storage, buffers, 16);
    for n in 1..=2 {
        drop(publish(storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    settle(storage, &mut dev.volume, &dev.control);
    serve(storage);
    READER_SCENE.with(|cell| cell.set(Some(storage)));
    INTERPOSE_BEFORE_COMMIT.with(|hook| {
        hook.set(Some(|| {
            let storage = READER_SCENE.with(std::cell::Cell::get).unwrap();
            let mut reader = storage.register().unwrap();
            let lease = lookup(&mut reader, &key(1), 4).unwrap();
            READER_LEASE.with(|cell| *cell.borrow_mut() = Some(lease));
        }))
    });
    let holder = parked.then(|| hold_pool_gate_from_the_retirement(storage));
    let report = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    if let Some(holder) = holder {
        RETIREMENT_BARRIER
            .with(|cell| cell.borrow().clone().unwrap())
            .wait();
        holder.join().unwrap();
    }
    let Some(Commit::Evicted { victim, .. }) = report.commit else {
        panic!("the step evicts: {report:?}");
    };
    assert_eq!(report.mark_pending, parked);
    let slot = victim.slot_index();
    for _ in 0..4 {
        let _ = storage.certify(&mut generous()).unwrap();
        let _ = storage.service(&mut generous()).unwrap();
    }
    let current = storage.live_pool().unwrap().word(slot);
    assert_eq!(
        (word::refs(current), current & word::ANCHORED),
        (1, 0),
        "premise: the reader's right alone holds the victim"
    );
    if parked {
        let applied = storage.evict_step(&mut generous(), |_, _| false).unwrap();
        assert_eq!((applied.stale_marks, applied.mark_pending), (0, false));
    }
    (storage, dev, slot)
}

/// [`eviction_a_reader_holds`], then the lease is dropped and the slot awaits its unwritten REMOVE block with no
/// anchor and no right, as the eviction without a reader does.
fn eviction_awaiting_its_block_after_a_reader(parked: bool, low: u64) -> EvictionSeen {
    use super::super::super::evict_tests::generous;
    use super::super::super::word;
    let (storage, _dev, slot) = eviction_a_reader_holds(parked, low);
    drop(READER_LEASE.with(|cell| cell.borrow_mut().take()).unwrap());
    let mut awaiting = 0;
    for _ in 0..4 {
        awaiting = storage.service(&mut generous()).unwrap().awaiting_journal;
    }
    let current = storage.live_pool().unwrap().word(slot);
    assert_eq!(
        (awaiting, word::refs(current), current & word::ANCHORED),
        (1, 0, 0),
        "the slot awaits its block with no anchor and no right"
    );
    let domain = storage.domain_report().unwrap();
    let in_flight = (
        domain.in_flight,
        domain.in_flight_units,
        domain.pending_mark,
    );
    for _ in 0..8 {
        let _ = storage.maintain(&mut WorkBudget::new(1 << 20)).unwrap();
    }
    EvictionSeen {
        in_flight,
        members_after: storage.domain_report().unwrap().members,
    }
}

/// The low watermark one unit above what two published one-unit objects leave placeable.
fn low_one_unit_short() -> u64 {
    let marks = super::super::config::VolumeWatermarks {
        low_units: 4,
        min_free_slots: 1,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storage = super::sim_tests::storage_with(1, Some(marks));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    for n in 1..=2 {
        drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    storage.domain_report().unwrap().placeable_units + 1
}

/// A slot held only for its journal block keeps its eviction in flight when a reader's right outlived the anchor
/// and was released before the block persisted, so headroom short by one unit evicts one object, as it does with
/// no reader, whether the retirement recorded the mark under the gate or parked and its mark applied while the
/// right remained.
#[test]
fn an_eviction_awaiting_its_block_stays_in_flight_after_a_reader_releases_its_right() {
    let low = low_one_unit_short();
    let recorded = eviction_awaiting_its_block(false, low);
    assert_eq!(
        eviction_awaiting_its_block_after_a_reader(false, low),
        recorded,
        "the eviction a reader held past its anchor"
    );
    assert_eq!(
        eviction_awaiting_its_block_after_a_reader(true, low),
        recorded,
        "the parked eviction a reader held past its anchor"
    );
}

/// An evicted slot whose anchor is released while a reader's right remains stays in flight while its REMOVE block
/// is unwritten, and leaves flight at the first service call after the block persists: from then the right alone
/// holds the extent. The slot returns once the right is released.
#[test]
fn an_evicted_slot_a_reader_holds_leaves_flight_once_its_block_is_durable() {
    use super::super::super::evict_tests::generous;
    use super::super::super::word;
    let in_flight = |storage: &Storage<TestPlatform>| {
        let domain = storage.domain_report().unwrap();
        (domain.in_flight, domain.in_flight_units)
    };
    for parked in [false, true] {
        let (storage, mut dev, slot) = eviction_a_reader_holds(parked, low_one_unit_short());
        assert_eq!(
            in_flight(storage),
            (1, 1),
            "parked {parked}: block unwritten"
        );
        settle(storage, &mut dev.volume, &dev.control);
        let _ = storage.service(&mut generous()).unwrap();
        let current = storage.live_pool().unwrap().word(slot);
        assert_eq!(
            (in_flight(storage), word::refs(current)),
            ((0, 0), 1),
            "parked {parked}: the right alone holds the extent"
        );
        drop(READER_LEASE.with(|cell| cell.borrow_mut().take()).unwrap());
        let report = storage.service(&mut generous()).unwrap();
        let current = storage.live_pool().unwrap().word(slot);
        assert_eq!(
            (
                in_flight(storage),
                report.awaiting_journal,
                word::refs(current),
                word::state(current)
            ),
            ((0, 0), 0, 0, super::super::super::tables::SlotState::Free),
            "parked {parked}: the slot returned"
        );
    }
}

/// Drives the delta writer to a sealed block it cannot stage for want of a buffer: one try at 40, then a
/// try at 55, behind which the clock reads `behind`. Returns the writer's capture-mutex tries at a third stage at `third`.
fn tries_after_a_stage_at_55(behind: u64, third: u64) -> usize {
    let _kind = of_nvme();
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let limits = SuffixLimits {
        flush_ns: 10,
        ..SUFFIX_LIMITS
    };
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end: 16,
    };
    let mut log = super::super::super::recovery::suffix::SuffixLog::default();
    assert!(log.open((Crc32c::detect(), shard()), (limits, &layout()), own, 0));
    storage.with_suffix(|current| *current = log).unwrap();
    storage.platform.ticks(&[Some(1)]);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    storage.platform.ticks(&[Some(20)]);
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(delta_units(&dev.control), [DELTA]);
    let mut taken = Vec::new();
    while let Ok(buffer) = buffers.acquire(super::super::super::device::PoolKind::Maintenance) {
        taken.push(buffer);
    }
    drop(publish(&storage, &mut dev, &key(2), &[2; 40]).unwrap());
    let tries = || super::super::checkpoint::DELTA_TRIES.with(std::cell::Cell::get);
    storage.platform.ticks(&[Some(40)]);
    let before = tries();
    dev.volume.stage_delta();
    assert_eq!(tries() - before, 1, "the first try at 40");
    storage.platform.ticks(&[Some(45)]);
    dev.volume.stage_delta();
    assert_eq!(tries() - before, 1, "45 lies inside the flush interval");
    storage.platform.ticks(&[Some(55), Some(behind)]);
    dev.volume.stage_delta();
    assert_eq!(tries() - before, 2, "the second try at 55");
    storage.platform.ticks(&[Some(third)]);
    let earlier = tries();
    dev.volume.stage_delta();
    drop(taken);
    tries() - earlier
}

/// With every clock sample served, the try at 55 sets the next try one flush interval later, so a stage at 56 returns ahead of the capture mutex's try.
#[test]
fn a_served_clock_keeps_the_flush_interval_between_unstaged_tries() {
    assert_eq!(tries_after_a_stage_at_55(55, 56), 0);
}

/// The sample that woke the try at 55 also sets the next one. By hand: the flush interval is 10, so the block is due
/// again at 65, whatever the clock reads behind the wake. A stage that reads the clock again, at 64, asks at 74.
#[test]
fn a_try_paces_the_next_one_from_the_sample_that_woke_it() {
    assert_eq!(tries_after_a_stage_at_55(64, 64), 0);
    assert_eq!(tries_after_a_stage_at_55(64, 65), 1);
}

/// Each of the 12 ticks records one change and offers one write for unit 0. The journal cell writes one block per
/// tick, for a total of 12.
#[test]
fn a_block_sealed_in_each_tick_is_written_in_its_tick_beside_the_unit_cell_s_commands() {
    let storage = storage(1);
    let buffers = maintenance_buffers(2);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(&storage);
    let session = predecessor_session().get();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), None);
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: 9,
    };
    let mut stage = StagedCheckpoint::new(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        &mut possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    let before = delta_units(&dev.control).len();
    let (mut written, mut refused) = (Vec::new(), 0);
    for now in 1..=12_u64 {
        assert!(matches!(storage.probe_append(now), Some(Ok(_))), "{now}");
        match dev.volume.stage_unit_write(&possible, &mut stage, 0) {
            Ok(()) => {}
            Err(UnitRefused::Busy) => refused += 1,
            Err(other) => panic!("tick {now}: {other:?}"),
        }
        tick(&mut dev.volume, &dev.control);
        if dev.volume.take_unit().is_some() {
            written.push(now);
        }
    }
    let blocks = delta_units(&dev.control).len() - before;
    assert_eq!(
        (written, blocks, refused),
        (vec![2, 4, 6, 8, 10, 12], 12, 6),
        "(the ticks that returned a unit write, the blocks written, the tries refused)"
    );
}

#[path = "suffix_entry_cap_tests.rs"]
mod entry_cap;

/// The arena of [`arena_with`]`(4, 9)` with `count` maintenance buffers: one for the journal cell and one for each unit
/// command.
fn maintenance_buffers(count: u32) -> crate::storage::BufferArena<TestPlatform> {
    use super::super::super::volume_fixture::{BUFFER, maintenance_len, pools_maintained};
    let platform = TestPlatform::heap(4096);
    pools_maintained(
        platform,
        (4, BUFFER),
        (9, BUFFER),
        (count, maintenance_len()),
        0,
    )
}

fn three_sealed_blocks<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a crate::storage::BufferArena<TestPlatform>,
) -> (Device<'s, 'a>, PossiblyNamed, StagedCheckpoint, u64) {
    let mut dev = tenure(storage, buffers, 16);
    for n in 1..=4 {
        drop(publish(storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    settle(storage, &mut dev.volume, &dev.control);
    storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(storage);
    let session = predecessor_session().get();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), None);
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: 9,
    };
    let stage = StagedCheckpoint::new(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        &mut possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    settle(storage, &mut dev.volume, &dev.control);
    let first = storage.with_suffix(|log| log.durable()).unwrap();
    let mut budget = WorkBudget::new(1 << 20);
    for n in 2..=4 {
        let removed = storage.invalidate(&key(n), 4, &mut budget).unwrap().removed;
        assert!(removed.is_some(), "key {n}");
        storage.with_suffix(SuffixLog::seal_cut).unwrap();
    }
    assert_eq!(storage.with_suffix(|log| log.head()), Ok(first + 3));
    (dev, possible, stage, first)
}

/// Each row charges the share until it holds one unit and 16 journal blocks, and then a block less. A pass whose
/// command asks for its own room alone goes ahead of the journal's blocks there. A pressed pass pays for one unit in four, and
/// a volume that adds the journal's blocks ahead of that price asks for 5 units where 17 stand here.
#[test]
fn a_checkpoint_unit_asks_for_a_journal_command_s_room_beside_its_own_on_ebs_alone() {
    use super::super::super::recovery::IoClass;
    use crate::bind::DeviceKind::{Ebs, Hdd, Nvme};
    let rows = [(Ebs, false), (Nvme, true), (Hdd, true)];
    let prices = [(1, None), (4, Some((1, 4)))];
    for ((kind, goes), (units, price)) in rows
        .into_iter()
        .flat_map(|row| prices.map(|price| (row, price)))
    {
        let _kind = of_kind(kind);
        let storage = storage(1);
        let buffers = run_arena();
        let mut dev = tenure(&storage, &buffers, 16);
        settle(&storage, &mut dev.volume, &dev.control);
        dev.volume.price_units(price, false);
        let (now, unit) = (dev.volume.recovery.now(), IO_UNIT as u64);
        let share = &mut dev.volume.recovery_io;
        let taken = share
            .bulk_room()
            .checked_sub(17 * unit)
            .expect("premise: an empty share holds 17 units");
        assert!(share.admit(now, taken, IoClass::Bulk));
        assert!(
            dev.volume.unit_share_holds(units),
            "{kind} {price:?}: room for 17"
        );
        assert!(dev.volume.recovery_io.admit(now, unit, IoClass::Bulk));
        assert_eq!(
            dev.volume.unit_share_holds(units),
            goes,
            "{kind} {price:?}: room for 16"
        );
        dev.volume.bound_journal_run(false);
        assert!(
            dev.volume.unit_share_holds(units),
            "{kind} {price:?}: a volume that states no rate sends one block a command, or the kind keeps no such room"
        );
    }
}

#[test]
fn a_sealed_block_that_found_no_buffer_on_ebs_goes_at_the_next_poll_and_waits_for_no_second_interval()
 {
    use crate::bind::DeviceKind::Ebs;
    use crate::storage::device::{AttachShape, PoolKind};
    const POLL_NS: u64 = 10_000;
    let _kind = of_kind(Ebs);
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let limits = SuffixLimits {
        flush_ns: AttachShape::suffix_flush_ns(Ebs),
        rest_ns: AttachShape::suffix_rest_ns(Ebs),
        ..SUFFIX_LIMITS
    };
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end: 16,
    };
    let mut log = super::super::super::recovery::suffix::SuffixLog::default();
    assert!(log.open((Crc32c::detect(), shard()), (limits, &layout()), own, 0));
    storage.with_suffix(|current| *current = log).unwrap();
    storage.platform.ticks(&[Some(1)]);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap());
    let taken: Vec<_> =
        std::iter::from_fn(|| buffers.acquire(PoolKind::Maintenance).ok()).collect();
    let aged = 1 + u64::from(limits.flush_ns);
    storage.platform.ticks(&[Some(aged)]);
    tick(&mut dev.volume, &dev.control);
    assert_eq!(
        (log_ends(&storage), delta_units(&dev.control)),
        ((1, 0), vec![]),
        "premise: the block is sealed at its interval and finds no buffer"
    );
    drop(taken);
    storage.platform.ticks(&[Some(aged + POLL_NS)]);
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(
        (log_ends(&storage), delta_units(&dev.control)),
        ((1, 1), vec![DELTA]),
        "a writer that waits one flush interval between tries sends it 2 ms later"
    );
}

fn unit_write_charge(price: Option<(u64, u64)>) -> u64 {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut dev, possible, mut stage, _) = three_sealed_blocks(&storage, &buffers);
    settle(&storage, &mut dev.volume, &dev.control);
    let before = dev.volume.recovery_io_peak().0;
    dev.volume.price_units(price, false);
    assert!(dev.volume.unit_share_holds(1));
    dev.volume
        .stage_unit_write(&possible, &mut stage, 0)
        .unwrap();
    let done = (0..64).find_map(|_| {
        tick(&mut dev.volume, &dev.control);
        dev.volume.take_unit()
    });
    assert!(
        matches!(done, Some(UnitDone::Written { count: 1, .. })),
        "{done:?}"
    );
    dev.volume.recovery_io_peak().0 - before
}

#[test]
fn a_pressed_pass_s_unit_write_is_charged_the_fast_interval_s_part_of_its_bytes() {
    assert_eq!(
        unit_write_charge(None),
        4_096,
        "control: a unit write under no price is charged its 4,096 bytes"
    );
    assert_eq!(unit_write_charge(Some((20_480, 40_960))), 2_048);
    assert_eq!(unit_write_charge(Some((1, 3))), 1_366);
    assert_eq!(unit_write_charge(Some((40_960, 40_960))), 4_096);
    assert_eq!(unit_write_charge(Some((40_960, 20_480))), 4_096);
}

/// JOURNAL-PRICE: one journal block's charge on the share of a volume whose pass set `price`.
fn journal_write_charge(price: Option<(u64, u64)>, paired: bool) -> u64 {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut dev, _possible, _stage, first) = three_sealed_blocks(&storage, &buffers);
    settle(&storage, &mut dev.volume, &dev.control);
    let before = dev.volume.recovery_io_peak().0;
    dev.volume.price_units(price, paired);
    assert!(matches!(storage.probe_append(1), Some(Ok(_))));
    storage.with_suffix(SuffixLog::seal_cut).unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(
        log_ends(&storage),
        (first + 4, first + 4),
        "premise: one more block is written"
    );
    dev.volume.recovery_io_peak().0 - before
}

#[test]
fn a_journal_block_beside_a_pressed_pass_is_charged_the_part_that_a_unit_is_charged() {
    assert_eq!(
        journal_write_charge(None, false),
        4_096,
        "control: beside no pressed pass a block is charged its 4,096 bytes"
    );
    assert_eq!(
        journal_write_charge(Some((3, 8)), false),
        1_536,
        "beside a pressed pass of one unit command, as on nvme, a block is charged the part of a unit"
    );
    assert_eq!(
        journal_write_charge(Some((122_071, 122_071)), false),
        4_096,
        "a pass whose one interval is the paced one, as on hdd, lowers no charge"
    );
    assert_eq!(journal_write_charge(Some((1, 4)), true), 1_024);
    assert_eq!(journal_write_charge(Some((1, 3)), true), 1_366);
}

/// UNIT-BESIDE-JOURNAL: a read-back that the device answers late holds the unit cell. Three blocks sealed beside it
/// take the journal cell one after another and persist while the read-back is outstanding, and the read-back then
/// verifies its unit. With unit commands in the journal cell the three blocks stay unwritten behind the read-back.
#[test]
fn three_blocks_sealed_beside_a_read_back_the_device_holds_persist_ahead_of_its_answer() {
    let storage = storage(1);
    let buffers = maintenance_buffers(2);
    let (mut dev, possible, mut stage, first) = three_sealed_blocks(&storage, &buffers);
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(log_ends(&storage), (first + 3, first + 3), "premise");
    let slot = stage.slot();
    dev.volume
        .stage_unit_write(&possible, &mut stage, 0)
        .unwrap();
    let written = (0..64).find_map(|_| {
        tick(&mut dev.volume, &dev.control);
        dev.volume.take_unit_for(&mut stage)
    });
    assert!(
        matches!(written, Some(UnitDone::Written { count: 1, .. })),
        "{written:?}"
    );
    dev.volume.stage_unit_read(&possible, (slot, 0)).unwrap();
    tick(&mut dev.volume, &dev.control);
    let (read_back, _) = *submitted(&dev.control, Operation::Read).last().unwrap();
    dev.control.hold(read_back);
    for now in 1..=3 {
        assert!(matches!(storage.probe_append(now), Some(Ok(_))), "{now}");
        storage.with_suffix(SuffixLog::seal_cut).unwrap();
    }
    for _ in 0..8 {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        (log_ends(&storage), dev.volume.take_unit()),
        ((first + 6, first + 6), None),
        "(the log's head and durable end, the read-back's result) while the device holds the read-back"
    );
    dev.control.release(read_back);
    let read = (0..64).find_map(|_| {
        tick(&mut dev.volume, &dev.control);
        dev.volume.take_unit_for(&mut stage)
    });
    assert!(
        matches!(read, Some(UnitDone::Read { count: 1, .. })) && stage.unit_verified(0),
        "{read:?}"
    );
}

#[test]
fn the_write_past_the_bound_on_open_writes_waits_and_the_journal_s_blocks_persist_beside_those_that_hold_it()
 {
    use super::super::super::device::{PoolKind, Refusal};
    use super::super::super::volume_fixture::{BUFFER, TABLE, maintenance_len, pools_maintained};
    use super::super::volume_tests::{last_submitted, write, write_set};
    for (most, table) in [(2, 8), (16, 48)] {
        let storage = storage(1);
        let platform = TestPlatform::heap(4096);
        let receive = (most + 7, BUFFER);
        let maintained = (2, maintenance_len());
        let buffers = pools_maintained(platform, (4, BUFFER), receive, maintained, 0);
        TABLE.set(Some(table));
        let (mut dev, _possible, _stage, first) = three_sealed_blocks(&storage, &buffers);
        TABLE.set(None);
        dev.volume.bound_open_writes(most);
        let mut reservations = Vec::new();
        for nth in 0..=most {
            let (reservation, set) = write_set(&storage, &mut dev.volume, 1);
            reservations.push(reservation);
            let buffer = buffers.acquire(PoolKind::ReceiveWrite).unwrap();
            let taken = write(&mut dev.volume, set, buffer, 0).map_err(|(_, refusal)| refusal);
            if nth < most {
                assert_eq!(taken, Ok(IO_UNIT as u32), "write {nth}");
                dev.control.hold(last_submitted(&dev.control));
            } else {
                assert_eq!(taken, Err(Refusal::TableFull { abandoned: 0 }));
            }
        }
        assert_eq!(log_ends(&storage), (first + 3, first), "premise: {most}");
        let (named, _) = dev.control.named_writes();
        for _ in 0..8 {
            tick(&mut dev.volume, &dev.control);
        }
        assert_eq!(
            (log_ends(&storage), dev.volume.write_room()),
            ((first + 3, first + 3), 0),
            "{most}: (the log's head and durable end, the fills' room) while the device holds the writes"
        );
        let lanes = dev.control.named_writes();
        assert_eq!(
            lanes,
            (named, None),
            "{most}: the journal's writes carry no name"
        );
        drop(dev);
        drop(reservations);
    }
}

/// UNIT-BESIDE-JOURNAL under a pass that pairs its commands: the device holds a read-back and the write of the next
/// unit, each of which takes one place of the fills' writes, and three blocks sealed beside them persist. A pass that
/// does not pair its commands is refused the second, and a second read-back is refused while the first one's bytes
/// wait to be compared.
#[test]
fn a_journal_block_persists_beside_the_read_back_and_the_write_that_a_paired_pass_has_out() {
    let storage = storage(1);
    let buffers = maintenance_buffers(3);
    let (mut dev, possible, mut stage, first) = three_sealed_blocks(&storage, &buffers);
    settle(&storage, &mut dev.volume, &dev.control);
    let slot = stage.slot();
    let done = |dev: &mut Device<'_, '_>, stage: &mut StagedCheckpoint, unit: u32| {
        (0..64).find_map(|_| {
            tick(&mut dev.volume, &dev.control);
            dev.volume.take_unit_at(stage, unit)
        })
    };
    (dev.volume.stage_unit_write(&possible, &mut stage, 0)).unwrap();
    assert!(matches!(
        done(&mut dev, &mut stage, 0),
        Some(UnitDone::Written { unit: 0, .. })
    ));
    let idle = dev.volume.write_room();
    dev.volume.stage_unit_read(&possible, (slot, 0)).unwrap();
    let alone = dev.volume.write_room();
    assert_eq!(
        dev.volume.stage_unit_write(&possible, &mut stage, 1),
        Err(UnitRefused::Busy),
        "one command at a time"
    );
    dev.volume.price_units(None, true);
    (dev.volume.stage_unit_write(&possible, &mut stage, 1)).unwrap();
    let paired = dev.volume.write_room();
    assert!(
        idle >= alone && alone == paired + 1,
        "the write takes a place of the fills' writes: {idle}, {alone}, {paired}"
    );
    tick(&mut dev.volume, &dev.control);
    let (read_back, _) = *submitted(&dev.control, Operation::Read).last().unwrap();
    let (write, _) = *submitted(&dev.control, Operation::Write).last().unwrap();
    dev.control.hold(read_back);
    dev.control.hold(write);
    for now in 1..=3 {
        assert!(matches!(storage.probe_append(now), Some(Ok(_))), "{now}");
        storage.with_suffix(SuffixLog::seal_cut).unwrap();
    }
    for _ in 0..8 {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        (log_ends(&storage), dev.volume.take_unit()),
        ((first + 6, first + 6), None),
        "(the log's head and durable end, a unit's result) while the device holds both commands"
    );
    dev.control.release(write);
    assert!(matches!(
        done(&mut dev, &mut stage, 1),
        Some(UnitDone::Written { unit: 1, .. })
    ));
    let second = (slot, 1);
    assert_eq!(
        dev.volume.stage_unit_read(&possible, second),
        Err(UnitRefused::Busy),
        "the first read-back is out"
    );
    dev.control.release(read_back);
    for _ in 0..8 {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        dev.volume.stage_unit_read(&possible, second),
        Err(UnitRefused::Busy),
        "the first read-back's bytes wait"
    );
    assert!(done(&mut dev, &mut stage, 0).is_some() && stage.unit_verified(0));
    dev.volume.stage_unit_read(&possible, second).unwrap();
    assert!(done(&mut dev, &mut stage, 1).is_some() && stage.unit_verified(1));
}

#[path = "admitted_layout_tests.rs"]
mod admitted_layout;

#[path = "suffix_lost_try_tests.rs"]
mod lost_tries;

#[path = "suffix_run_resend_tests.rs"]
mod run_resends;

#[path = "suffix_run_share_tests.rs"]
mod run_share;

fn of_hdd() -> super::super::super::volume_fixture::OfKind {
    super::super::super::volume_fixture::OfKind::hold(|facts| {
        facts.kind = crate::bind::DeviceKind::Hdd;
    })
}

/// Holds this thread's logs to fewer blocks a command, until it drops.
struct HeldRun;

impl HeldRun {
    fn of(blocks: usize) -> Self {
        SuffixLog::hold_runs(blocks);
        Self
    }
}

impl Drop for HeldRun {
    fn drop(&mut self) {
        SuffixLog::hold_runs(0);
    }
}

fn of_ebs() -> super::super::super::volume_fixture::OfKind {
    super::super::super::volume_fixture::OfKind::hold(|facts| {
        facts.kind = crate::bind::DeviceKind::Ebs;
    })
}

fn of_kind(kind: crate::bind::DeviceKind) -> super::super::super::volume_fixture::OfKind {
    use crate::bind::DeviceKind::{Ebs, Hdd, Nvme};
    match kind {
        Hdd => of_hdd(),
        Nvme => of_nvme(),
        Ebs => of_ebs(),
    }
}

fn of_nvme() -> super::super::super::volume_fixture::OfKind {
    super::super::super::volume_fixture::OfKind::hold(|facts| {
        facts.kind = crate::bind::DeviceKind::Nvme;
    })
}

fn run_arena() -> super::super::super::device::BufferArena<TestPlatform> {
    use super::super::super::volume_fixture::MAINTENANCE_LEN;
    MAINTENANCE_LEN.with(|len| len.set(8 * IO_UNIT as u32));
    let buffers = arena_with(4, 9);
    MAINTENANCE_LEN.with(|len| len.set(0));
    buffers
}

fn delta_commands(control: &SimControl) -> Vec<(u64, u32)> {
    (submitted(control, Operation::Write).into_iter())
        .map(|(token, start)| {
            let len = control.submitted_write_len(token).expect("a write");
            (start / IO_UNIT as u64, len / IO_UNIT as u32)
        })
        .filter(|(unit, _)| (DELTA..prefix()).contains(unit))
        .collect()
}

fn sealed_removal(storage: &Storage<TestPlatform>, slot: usize) -> u64 {
    use super::super::super::recovery::delta_tests::{remove, wide};
    let record = remove(&wide(slot, 8 * slot as u64, 1), Cause::Evict);
    let sealed = storage.with_suffix(|log| {
        let appended = log.append(1, &record);
        log.seal();
        appended
    });
    sealed.unwrap().expect("the record") >> LSN_SHIFT
}

fn log_ends(storage: &Storage<TestPlatform>) -> (u64, u64) {
    storage
        .with_suffix(|log| (log.head(), log.durable()))
        .unwrap()
}

#[test]
fn on_every_kind_the_sealed_blocks_go_in_one_command() {
    use crate::bind::DeviceKind::{Ebs, Hdd, Nvme};
    for kind in [Ebs, Nvme, Hdd] {
        let _kind = of_kind(kind);
        let storage = storage(1);
        let buffers = run_arena();
        let mut dev = tenure(&storage, &buffers, 16);
        open_flushing(&storage);
        storage.platform.ticks(&[Some(1)]);
        for slot in 0..3 {
            assert_eq!(sealed_removal(&storage, slot), slot as u64);
        }
        assert_eq!(log_ends(&storage), (3, 0));
        settle(&storage, &mut dev.volume, &dev.control);
        assert_eq!(delta_commands(&dev.control), [(DELTA, 3)], "{kind}");
        assert_eq!(log_ends(&storage), (3, 3), "{kind}");
        for lsn in 0..3 {
            assert_eq!(
                block_records(&dev.control, lsn).len(),
                1,
                "{kind}: the block of LSN {lsn} on its unit"
            );
        }
    }
}

#[test]
fn a_failed_or_short_journal_command_on_every_kind_is_outstanding_until_its_terminal_and_its_blocks_go_again()
 {
    let failed = Fault::Status(DeviceStatus::Kernel(-5));
    use crate::bind::DeviceKind::{Ebs, Hdd, Nvme};
    for (fault, kind) in [failed, Fault::Short { units: 1 }]
        .into_iter()
        .flat_map(|fault| [Ebs, Nvme, Hdd].map(|kind| (fault, kind)))
    {
        let _kind = of_kind(kind);
        let storage = storage(1);
        let buffers = run_arena();
        let mut dev = tenure(&storage, &buffers, 16);
        open_flushing(&storage);
        storage.platform.ticks(&[Some(1)]);
        for slot in 0..3 {
            sealed_removal(&storage, slot);
        }
        let token = first_write(&mut dev, 0).expect("the command of blocks 0 to 2");
        dev.control.hold(token);
        sealed_removal(&storage, 3);
        for _ in 0..8 {
            tick(&mut dev.volume, &dev.control);
        }
        assert_eq!(
            delta_commands(&dev.control),
            [(DELTA, 3)],
            "{fault:?}: no second command ahead of the first one's terminal"
        );
        assert_eq!(log_ends(&storage), (4, 0), "{fault:?}");
        dev.control.fault(token, fault);
        dev.control.release(token);
        settle(&storage, &mut dev.volume, &dev.control);
        assert_eq!(
            delta_commands(&dev.control),
            [(DELTA, 3), (DELTA, 3), (DELTA + 3, 1)],
            "{fault:?}: the next command is the failed one's three blocks, and the block sealed since follows it"
        );
        assert_eq!(log_ends(&storage), (4, 4), "{fault:?}");
    }
}

#[test]
fn a_checkpoint_unit_waits_from_a_journal_command_s_posted_error_until_its_retry_completes() {
    let _kind = of_hdd();
    let storage = storage(1);
    let buffers = run_arena();
    let mut dev = tenure(&storage, &buffers, 16);
    open_flushing(&storage);
    storage.platform.ticks(&[Some(1)]);
    for slot in 0..3 {
        sealed_removal(&storage, slot);
    }
    let token = first_write(&mut dev, 0).expect("the command of blocks 0 to 2");
    dev.control.hold(token);
    assert!(
        dev.volume.unit_share_holds(1),
        "premise: the share holds a unit beside the first attempt"
    );
    dev.control
        .fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
    dev.control.release(token);
    let mut ticks = 0;
    while delta_commands(&dev.control).len() < 2 {
        ticks += 1;
        assert!(ticks < 16, "the retry is submitted");
        tick(&mut dev.volume, &dev.control);
    }
    let (retry, _) = *submitted(&dev.control, Operation::Write).last().unwrap();
    dev.control.hold(retry);
    for _ in 0..4 {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(log_ends(&storage), (3, 0), "premise: the retry is out");
    assert!(
        !dev.volume.unit_share_holds(1),
        "behind the posted error the share admits no unit ahead of the retry's terminal"
    );
    dev.control.release(retry);
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(log_ends(&storage), (3, 3));
    assert!(
        dev.volume.unit_share_holds(1),
        "the retry completed, and the share holds a unit again"
    );
}

#[test]
fn a_journal_command_that_the_device_tears_ahead_of_its_first_block_reads_as_the_tail_by_the_command_its_blocks_name()
 {
    use super::super::super::recovery::delta_replay_oracle::replay;
    use super::super::super::recovery::delta_replay_tests::limits;
    use super::super::super::recovery::delta_tests::wide;
    let _kind = of_hdd();
    let storage = storage(1);
    let buffers = run_arena();
    let mut dev = tenure(&storage, &buffers, 16);
    open_flushing(&storage);
    storage.platform.ticks(&[Some(1)]);
    sealed_removal(&storage, 0);
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(log_ends(&storage), (1, 1), "the removal of A is durable");
    for slot in 1..4 {
        sealed_removal(&storage, slot);
    }
    let token = first_write(&mut dev, 1).expect("the command of blocks 1 to 3");
    assert_eq!(delta_commands(&dev.control), [(DELTA, 1), (DELTA + 1, 3)]);
    let media = dev.control.shared_media();
    let first = (DELTA + 1) as usize * IO_UNIT;
    let before = media.borrow()[first..first + IO_UNIT].to_vec();
    dev.control.fault(token, Fault::DropCompletion);
    for _ in 0..8 {
        tick(&mut dev.volume, &dev.control);
    }
    media.borrow_mut()[first..first + IO_UNIT].copy_from_slice(&before);
    assert_eq!(
        log_ends(&storage),
        (4, 1),
        "a command with no completion makes no block durable"
    );

    let base: Vec<_> = (0..4).map(|slot| wide(slot, 8 * slot as u64, 1)).collect();
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end: 16,
    };
    let replayed = || {
        let reader = (Crc32c::detect(), shard(), predecessor_session().get() + 2);
        let read = |lsn: u64, unit: &mut [u8; IO_UNIT]| {
            let at = (DELTA + lsn) as usize * IO_UNIT;
            unit.copy_from_slice(&media.borrow()[at..at + IO_UNIT]);
            true
        };
        let bounds = (&layout(), &limits());
        replay(reader, bounds, base.clone(), 0, &[own], read).unwrap()
    };
    let hdd = replayed();
    assert_eq!(
        hdd.entries,
        base[1..],
        "A stays removed, and the removals of C and D behind the hole name nothing"
    );
    let tails: Vec<u64> = hdd.report.tails.iter().map(|hole| hole.lsn).collect();
    assert_eq!((tails, hdd.report.behind.clone()), (vec![1], vec![(1, 2)]));
    assert!(hdd.report.damage.is_empty() && hdd.installable());
    let named = |lsn: u64| {
        let at = (DELTA + lsn) as usize * IO_UNIT;
        super::super::super::recovery::delta::command(lsn, &media.borrow()[at..at + IO_UNIT])
    };
    assert_eq!(
        [2, 3].map(named),
        [1, 1],
        "each landed block names the command that started at block 1"
    );
}

#[derive(Debug)]
struct RefilledSeen {
    outcome: MetadataOutcome,
    damage: u32,
    tails: u32,
    behind: u64,
    entry: Option<Looked>,
    bystander: Option<Looked>,
    refill: Option<Looked>,
}

fn refilled_behind_a_lost_block(hdd: bool) -> RefilledSeen {
    use super::super::super::boundary_tests::free_runs;
    use super::super::super::device::BlockWrite;
    use super::super::super::evict::Commit;
    use super::super::super::evict_tests::generous;
    use super::super::super::recovery::delta::{Block, Identity, verifies};
    use super::super::super::volume_fixture::{extent, identity_bytes};
    const BYSTANDER: u8 = 1;
    const ENTRY: u8 = 2;
    const LOST: u8 = 3;
    const REFILL: u8 = 4;
    let body = |n: u8| vec![n; 40];
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let media = dev.control.shared_media();
    let session = predecessor_session().get();
    let suffix = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let records = shard_store_with(named(), false, 4, (0, &[suffix]));
    let holds = |medium: &[u8], lsn: u64| {
        let at = (DELTA + lsn) as usize * IO_UNIT;
        let block = Block {
            shard: shard(),
            session,
            lsn,
        };
        let unit = &medium[at..at + IO_UNIT];
        verifies(Crc32c::detect(), BlockWrite::Atomic, block, session, unit)
    };

    let mut id = None;
    for n in [BYSTANDER, ENTRY] {
        let lease = publish(&storage, &mut dev, &key(n), &body(n)).expect("premise: it publishes");
        id = id.or((n == ENTRY).then(|| lease.id()));
    }
    let id = id.expect("the entry");
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    let mut host = client(&records);
    let read = host
        .read::<ShardRecord>(super::super::super::store::Key::Shard(shard()))
        .unwrap();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
    entry_cap::publish_pass(
        &storage,
        &mut dev,
        (&mut host, &mut possible),
        (&read, Own::of(read.value()), Some(named())),
        (session, counter),
    );
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let locator = storage.live_pool().unwrap().records()[id.slot_index()].locator();

    let (_, r, idle) = log(&storage);
    assert!(idle && r == 2, "premise: the cut stands at LSN 2: {r}");
    drop(publish(&storage, &mut dev, &key(LOST), &body(LOST)).expect("premise: it publishes"));
    settle(&storage, &mut dev.volume, &dev.control);
    {
        let mut reader = storage.register().unwrap();
        let held: Vec<_> = [BYSTANDER, LOST]
            .iter()
            .map(|n| lookup(&mut reader, &key(*n), 4).unwrap())
            .collect();
        let victim = (0..64).find_map(|_| {
            let step = storage.evict_step(&mut generous(), |_, _| true).unwrap();
            match step.commit {
                Some(Commit::Evicted { victim, .. }) => Some(victim),
                _ => None,
            }
        });
        assert_eq!(victim, Some(id), "premise: the eviction takes the entry");
        drop(held);
    }
    settle(&storage, &mut dev.volume, &dev.control);
    let prefix = (dev.volume.journal_words.prefix).load(std::sync::atomic::Ordering::Acquire);
    assert!(prefix > r + 1, "premise: the removal's block is durable");
    serve(&storage);
    let (first, units) = (locator.start_unit(), u64::from(locator.len_units()));
    let returned = (free_runs(&storage).into_iter())
        .any(|(start, len)| start <= first && first + units <= start + len);
    assert!(returned, "premise: slot service returned the entry's units");
    let refilled = publish(&storage, &mut dev, &key(REFILL), &body(REFILL));
    let refilled = refilled.expect("premise: the refill publishes");
    let theirs = Identity {
        key: key(REFILL),
        allocation: refilled.id().record_tag(),
        session,
        version: 0,
    };
    drop(refilled);
    assert!(
        extent(&storage, &dev.control, locator)
            == identity_bytes(&storage, &theirs, &key(REFILL)[..4], &body(REFILL)),
        "premise: the entry's unit holds the refill's record"
    );
    settle(&storage, &mut dev.volume, &dev.control);
    assert!(dev.control.held().is_empty());
    drop(dev);
    {
        let mut medium = media.borrow_mut();
        let block = (DELTA + r) as usize * IO_UNIT;
        (medium[block..block + IO_UNIT].iter_mut()).for_each(|byte| *byte = !*byte);
        assert!(
            !holds(&medium, r) && holds(&medium, r + 1) && holds(&medium, r + 2),
            "premise: block 2 is lost, and the removal's block and the refill's stand whole behind it"
        );
    }
    let _kind = hdd.then(of_hdd);
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    takeover(
        &records,
        &media,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            let warm = volume.recovery_report().warm;
            let mut seen = RefilledSeen {
                outcome: volume.metadata_outcome(),
                damage: warm.suffix_damage,
                tails: warm.suffix_tails,
                behind: warm.suffix_behind,
                entry: None,
                bystander: None,
                refill: None,
            };
            if seen.outcome != MetadataOutcome::Open {
                return seen;
            }
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            let mut looked = |n: u8| {
                lookup(&mut reader, &key(n), 4).map(|lease| {
                    let delivered = read_back(volume, control, &lease);
                    (delivered.status, delivered.bytes)
                })
            };
            seen.entry = Some(looked(ENTRY));
            seen.bystander = Some(looked(BYSTANDER));
            seen.refill = Some(looked(REFILL));
            seen
        },
    )
}

#[test]
fn a_lost_block_under_two_whole_blocks_of_later_commands_is_damage_on_hdd_and_on_ebs_behind_a_refilled_unit()
 {
    for hdd in [true, false] {
        let seen = refilled_behind_a_lost_block(hdd);
        assert_eq!(
            (seen.damage, seen.tails, seen.behind),
            (1, 0, 0),
            "{hdd}: {seen:?}"
        );
        assert!(
            seen.outcome != MetadataOutcome::Open && seen.entry.is_none(),
            "{hdd}: {seen:?}"
        );
        assert!(
            seen.bystander.is_none() && seen.refill.is_none(),
            "no read behind a refused load, {hdd}: {seen:?}"
        );
    }
}

fn answer_of(looked: &Looked, own: &[u8]) -> &'static str {
    match looked {
        Ok((ReadStatus::Complete, got)) if got[..] == *own => "own",
        Ok((ReadStatus::Complete, _)) => "OTHER-BYTES",
        Ok((ReadStatus::HeaderMismatch(_), got)) if got.is_empty() => "header-refused",
        Ok(_) => "other-status",
        Err(LookupError::Missing) => "missing",
        Err(_) => "lookup-error",
    }
}

fn end_of(seen: &RemovalSeen) -> String {
    let draw = &seen.draw;
    let entry = key(draw.entry);
    let first = bytes(&entry, &draw.body(draw.entry));
    let second = bytes(&entry, &draw.replacement());
    let removed = match &seen.removed {
        None => "-",
        Some(Ok((ReadStatus::Complete, got))) if *got == first => "first",
        Some(Ok((ReadStatus::Complete, got))) if *got == second => "second",
        Some(looked) => answer_of(looked, &[]),
    };
    let (later, ahead) = (objects_behind(draw), objects_ahead(draw));
    let ahead_seen = ROWS_AHEAD_SEEN.with(|seen| std::mem::take(&mut *seen.borrow_mut()));
    let own = |n: u8| bytes(&key(n), &draw.body(n));
    let answers = |looked: &[Looked], names: &[u8], want: &str| {
        (looked.iter().zip(names))
            .filter(|(looked, n)| answer_of(looked, &own(**n)) == want)
            .count()
    };
    let by: Vec<u8> = draw.bystanders().collect();
    let wrong = answers(&seen.later, &later, "OTHER-BYTES")
        + answers(&seen.bystanders, &by, "OTHER-BYTES")
        + answers(&ahead_seen, &ahead, "OTHER-BYTES");
    format!(
        "{:?} damage={} tails={} behind={} removed={removed} later={}/{} ahead={}/{} bystanders={}/{} wrong={wrong}",
        seen.outcome,
        seen.damage,
        seen.tails,
        seen.behind,
        answers(&seen.later, &later, "own"),
        later.len(),
        answers(&ahead_seen, &ahead, "own"),
        ahead.len(),
        answers(&seen.bystanders, &by, "own"),
        by.len(),
    )
}

#[test]
fn a_written_block_that_reads_as_fresh_media_under_a_whole_block_is_suffix_damage_on_every_kind() {
    use crate::bind::DeviceKind::{Ebs, Hdd, Nvme};
    let mut failed = Vec::new();
    for kind in [Ebs, Nvme, Hdd] {
        for root in REMOVAL_ROOTS {
            let draw = RemovalDraw::of(root);
            ROWS_KIND.set(Some(kind));
            ROWS_AHEAD.set(1);
            ROWS_LOST.set(true);
            let lost = damaged_removal(Removal::Replaced, AtRest::Damaged, &draw);
            let lost_end = end_of(&lost);
            let whole = damaged_removal(Removal::Replaced, AtRest::Intact, &draw);
            let whole_end = end_of(&whole);
            ROWS_KIND.set(None);
            ROWS_AHEAD.set(0);
            ROWS_LOST.set(false);
            let second = bytes(&key(draw.entry), &draw.replacement());
            assert_eq!(
                (whole.outcome, &whole.removed),
                (
                    MetadataOutcome::Open,
                    &Some(Ok((ReadStatus::Complete, second)))
                ),
                "premise, {kind:?}, root {root}: with the block whole the load is open and the key answers its \
                 second publication: {whole_end}"
            );
            if lost.outcome == MetadataOutcome::Open || lost.damage != 1 {
                failed.push(format!("{kind:?}, root {root}: {lost_end}"));
            }
        }
    }
    assert!(
        failed.is_empty(),
        "a load took a written block that reads as fresh media, with a whole block of the same suffix behind it, \
         for the unflushed tail: {failed:#?}"
    );
}

#[derive(Debug)]
struct CommandRow {
    sent: Vec<Option<(u64, u32)>>,
    outcome: MetadataOutcome,
    report: (u32, u32, u64),
    answered: Option<[usize; 4]>,
}

fn completed_commands_row(
    (first, second): (usize, usize),
    lost: usize,
    kind: crate::bind::DeviceKind,
) -> Result<CommandRow, String> {
    use super::super::super::publication_tests::{DEADLINE, filled};
    use super::super::super::publish_tests::{TRIES, budget};
    use super::super::super::store::Key;
    const BYSTANDER: u8 = 2;
    let _kind = of_kind(kind);
    let storage = storage(1);
    let buffers = run_arena();
    let mut dev = tenure(&storage, &buffers, 16);
    let media = dev.control.shared_media();
    let session = predecessor_session().get();
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let records = shard_store_with(named(), false, 4, (0, &[own]));
    let owner = storage.index().expect("an indexed storage");
    let mut picks: Vec<Vec<u8>> = Vec::new();
    let mut next = 10_u8;
    for blocks in [first, second] {
        let (mut picked, mut routed) = (Vec::new(), [0_usize; 2]);
        while picked.len() < blocks && next <= 49 {
            let route = (owner.hasher)
                .route_unpaid(&key(next), &owner.geometry, crate::index::Prefetch::NONE)
                .expect("an enabled shard");
            if routed[route.shard().0] < 4 {
                routed[route.shard().0] += 1;
                picked.push(next);
            }
            next += 1;
        }
        if picked.len() != blocks {
            return Err(format!(
                "the fill tables hold {routed:?} fills, short of {blocks}"
            ));
        }
        picks.push(picked);
    }
    drop(publish(&storage, &mut dev, &key(BYSTANDER), &[BYSTANDER; 40]).unwrap());
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    let mut host = client(&records);
    let read = host.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
    let published = entry_cap::publish_pass(
        &storage,
        &mut dev,
        (&mut host, &mut possible),
        (&read, Own::of(read.value()), Some(named())),
        (session, counter),
    );
    let cut = log(&storage).1;
    if (published.value().cut, published.value().ancestry.as_slice()) != (cut, &[own][..]) {
        return Err("the record does not name the tenure's suffix above the cut".to_owned());
    }
    let mut lsn = cut;
    let mut sent = Vec::new();
    for picked in picks.iter().filter(|picked| !picked.is_empty()) {
        let written: Vec<_> = (picked.iter())
            .map(|&n| filled(&storage, &mut dev, &key(n), &[n; 40]))
            .collect();
        for fill in written {
            if let Err(refused) = fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget()) {
                return Err(format!("a fill is refused: {refused:?}"));
            }
            storage
                .with_suffix(|log| log.seal())
                .expect("the capture mutex");
        }
        settle(&storage, &mut dev.volume, &dev.control);
        for shard in 0..2 {
            let mut budget = WorkBudget::new(1 << 20);
            storage
                .service_fills(crate::index::ShardIndex(shard), 8, &mut budget)
                .unwrap();
        }
        let blocks = picked.len() as u64;
        let commands = delta_commands(&dev.control);
        let ends = log_ends(&storage);
        sent.push(commands.last().copied());
        let want = Some(&(DELTA + lsn, blocks as u32));
        if commands.last() != want || ends != (lsn + blocks, lsn + blocks) {
            return Err(format!(
                "the blocks went as {commands:?} and the log's ends read {ends:?}, from {lsn} over {blocks}"
            ));
        }
        lsn += blocks;
    }
    if !dev.control.held().is_empty() {
        return Err("the device holds a command at the crash".to_owned());
    }
    let mut from = cut;
    for blocks in picks.iter().map(|picked| picked.len() as u64) {
        for lsn in from..from + blocks {
            let at = (DELTA + lsn) as usize * IO_UNIT;
            let unit = &media.borrow()[at..at + IO_UNIT];
            assert_eq!(
                super::super::super::recovery::delta::command(lsn, unit),
                from,
                "{kind}: the volume's writer names in the block of LSN {lsn} the first LSN of its command"
            );
        }
        from += blocks;
    }
    drop(dev);
    let at = (DELTA + cut) as usize * IO_UNIT + (lost - 1) * IO_UNIT;
    media.borrow_mut()[at..at + IO_UNIT].fill(0);
    let reservation = a_holds_c_registered();
    let mut card = Card::new(c_pair(), &reservation);
    let all: Vec<u8> = picks.concat();
    let row = takeover(
        &records,
        &media,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            let warm = volume.recovery_report().warm;
            let outcome = volume.metadata_outcome();
            let report = (warm.suffix_damage, warm.suffix_tails, warm.suffix_behind);
            if outcome != MetadataOutcome::Open {
                return (outcome, report, None);
            }
            live(storage, volume);
            let mut read = |n: u8| match served(storage, volume, control, &key(n)) {
                Some(delivered) if delivered == bytes(&key(n), &[n; 40]) => 1_usize,
                Some(_) => 100,
                None => 0,
            };
            let ahead: usize = all[..lost - 1].iter().map(|&n| read(n)).sum();
            let gone = read(all[lost - 1]);
            let behind: usize = all[lost..].iter().map(|&n| read(n)).sum();
            (
                outcome,
                report,
                Some([ahead, gone, behind, read(BYSTANDER)]),
            )
        },
    );
    let (outcome, report, answered) = row;
    Ok(CommandRow {
        sent,
        outcome,
        report,
        answered,
    })
}

#[test]
fn a_block_lost_in_a_completed_command_is_damage_under_a_later_command_and_the_tail_with_its_own_command_alone_behind_it()
 {
    use crate::bind::DeviceKind::{Ebs, Hdd, Nvme};
    let mut classes = [[0_u32; 3]; 3];
    for (at, kind) in [Ebs, Nvme, Hdd].into_iter().enumerate() {
        for first in 2..=4_usize {
            for lost in 1..=first {
                for second in 0..=4_usize {
                    let named = format!("{kind} first={first} lost={lost} second={second}");
                    let row = completed_commands_row((first, second), lost, kind)
                        .unwrap_or_else(|premise| panic!("premise, {named}: {premise}"));
                    let behind = first - lost;
                    if second > 0 {
                        classes[at][0] += 1;
                        assert_eq!((row.report.0, row.report.1), (1, 0), "{named}: {row:?}");
                        assert!(
                            row.outcome != MetadataOutcome::Open && row.answered.is_none(),
                            "{named}: {row:?}"
                        );
                    } else {
                        classes[at][1 + usize::from(behind > 0)] += 1;
                        assert_eq!(row.outcome, MetadataOutcome::Open, "{named}: {row:?}");
                        assert_eq!(row.report, (0, 1, behind as u64), "{named}: {row:?}");
                        assert_eq!(
                            row.answered,
                            Some([lost - 1, 0, 0, 1]),
                            "the objects ahead of the lost block answer, and its own and the {behind} \
                             acknowledged behind it miss, {named}: {row:?}"
                        );
                    }
                }
            }
        }
    }
    assert_eq!(
        classes,
        [[36, 3, 6]; 3],
        "ebs, nvme, then hdd: damage, the tail at the last written block, the tail under blocks of the lost \
         block's own command"
    );
}

/// What a start read behind a journal command that was in flight when its owner ended.
#[derive(Debug)]
struct InFlightRow {
    outcome: MetadataOutcome,
    /// The suffixes whose first hole is damage, those whose first hole is the tail, and the blocks behind tails.
    report: (u32, u32, u64),
    /// The fill of the durable block that answers, the fills of the command that answer, in the command's order,
    /// and the bystander.
    answered: Option<(usize, Vec<usize>, usize)>,
}

/// A tenure on a device of `kind` publishes a pass, makes one fill's block durable and seals four more fills, a
/// block each. Its writer sends the four in one command, whose completion the device drops: the owner ends with
/// the command in flight. The device's reset ends the command with the blocks of `landed` on the medium, bit `n`
/// for the command's block `n`. Then the owner restarts on its own record (`restart`), or a successor takes the
/// shard over, and loads warm.
///
/// With `invalidated` the writer sends two blocks a command, so the first two of the four are durable. The fourth fill's
/// block stands open when they leave, and the command behind them takes it along with the third block. An INVALIDATE of
/// the fourth fill is acknowledged by its coverage page while that command is out, and the block of its REMOVE is lost.
fn in_flight_row(
    kind: crate::bind::DeviceKind,
    landed: u8,
    restart: bool,
    invalidated: bool,
) -> Result<InFlightRow, String> {
    use super::super::super::publication_tests::{DEADLINE, filled};
    use super::super::super::publish_tests::{TRIES, budget};
    use super::super::super::store::Key;
    const BYSTANDER: u8 = 2;
    const BLOCKS: usize = 4;
    let _kind = of_kind(kind);
    let storage = storage(1);
    let buffers = run_arena();
    let mut dev = tenure(&storage, &buffers, 16);
    if invalidated {
        // The log of a volume rests no block.
        let limits = SuffixLimits {
            rest_ns: 0,
            ..SUFFIX_LIMITS
        };
        open_under(&storage, limits);
    }
    let media = dev.control.shared_media();
    let session = predecessor_session().get();
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let records = shard_store_with(named(), false, 4, (0, &[own]));
    let owner = storage.index().expect("an indexed storage");
    let (mut picked, mut routed) = (Vec::new(), [0_usize; 2]);
    for n in 10..=49_u8 {
        let route = (owner.hasher)
            .route_unpaid(&key(n), &owner.geometry, crate::index::Prefetch::NONE)
            .expect("an enabled shard");
        if picked.len() <= BLOCKS && routed[route.shard().0] < 3 {
            routed[route.shard().0] += 1;
            picked.push(n);
        }
    }
    if picked.len() != BLOCKS + 1 {
        return Err(format!(
            "the fill tables hold {routed:?} fills, short of five"
        ));
    }
    drop(publish(&storage, &mut dev, &key(BYSTANDER), &[BYSTANDER; 40]).unwrap());
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    let mut host = client(&records);
    let read = host.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
    let published = entry_cap::publish_pass(
        &storage,
        &mut dev,
        (&mut host, &mut possible),
        (&read, Own::of(read.value()), Some(named())),
        (session, counter),
    );
    let cut = log(&storage).1;
    if (published.value().cut, published.value().ancestry.as_slice()) != (cut, &[own][..]) {
        return Err("the record does not name the tenure's suffix above the cut".to_owned());
    }
    // Each fill's payload is written ahead of the first publication, so no tick runs between two seals.
    fn seal_fills<'s>(
        storage: &'s Storage<TestPlatform>,
        dev: &mut Device<'s, '_>,
        fills: &[u8],
        open: Option<u8>,
    ) -> Result<(), String> {
        let written: Vec<_> = (fills.iter())
            .map(|&n| filled(storage, dev, &key(n), &[n; 40]))
            .collect();
        for (fill, &n) in written.into_iter().zip(fills) {
            fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())
                .map_err(|refused| format!("a fill is refused: {refused:?}"))?;
            if open != Some(n) {
                storage
                    .with_suffix(|log| log.seal())
                    .expect("the capture mutex");
            }
        }
        Ok(())
    }
    seal_fills(&storage, &mut dev, &picked[..1], None)?;
    settle(&storage, &mut dev.volume, &dev.control);
    if log_ends(&storage) != (cut + 1, cut + 1) {
        return Err("the first fill's block is not durable".to_owned());
    }
    let first = cut + 1;
    let span =
        (DELTA + first) as usize * IO_UNIT..(DELTA + first) as usize * IO_UNIT + BLOCKS * IO_UNIT;
    let before = media.borrow()[span.clone()].to_vec();
    let open = invalidated.then_some(picked[BLOCKS]);
    seal_fills(&storage, &mut dev, &picked[1..], open)?;
    let ahead = if invalidated { 2 } else { 0 };
    let _run = invalidated.then(|| HeldRun::of(2));
    if ahead > 0 && first_write(&mut dev, first).is_none() {
        return Err("the first two blocks were not submitted".to_owned());
    }
    let out = first + ahead as u64;
    let Some(token) = first_write(&mut dev, out) else {
        return Err("no command from the durable end was submitted".to_owned());
    };
    dev.control.fault(token, Fault::DropCompletion);
    for _ in 0..8 {
        tick(&mut dev.volume, &dev.control);
    }
    let commands = delta_commands(&dev.control);
    let ends = log_ends(&storage);
    if commands.last() != Some(&(DELTA + out, (BLOCKS - ahead) as u32)) || ends != (first + 4, out)
    {
        return Err(format!(
            "the blocks went as {commands:?} and the log's ends read {ends:?}"
        ));
    }
    if let Some(n) = open {
        let removed = storage.invalidate(&key(n), 4, &mut WorkBudget::new(1 << 20));
        if removed.map(|end| end.removed.is_some()) != Ok(true) {
            return Err("the INVALIDATE found no member".to_owned());
        }
        super::sim_tests::acknowledged_invalidation(&records, key(n));
    }
    {
        let mut media = media.borrow_mut();
        for at in ahead..BLOCKS {
            let unit = span.start + at * IO_UNIT..span.start + (at + 1) * IO_UNIT;
            let named = super::super::super::recovery::delta::command(
                first + at as u64,
                &media[unit.clone()],
            );
            if named != out {
                return Err(format!("block {at} names the command at LSN {named}"));
            }
            if landed >> (at - ahead) & 1 == 0 {
                let old = at * IO_UNIT..(at + 1) * IO_UNIT;
                media[unit].copy_from_slice(&before[old]);
            }
        }
    }
    drop(dev);
    type Served = ((u32, u32, u64), (usize, Vec<usize>, usize));
    fn served_by<'s>(
        storage: &'s Storage<TestPlatform>,
        volume: &mut super::sim_tests::Successor<'s, '_>,
        control: &SimControl,
        picked: &[u8],
    ) -> Served {
        let warm = volume.recovery_report().warm;
        let report = (warm.suffix_damage, warm.suffix_tails, warm.suffix_behind);
        let mut read = |n: u8| match served(storage, volume, control, &key(n)) {
            Some(delivered) if delivered == bytes(&key(n), &[n; 40]) => 1_usize,
            Some(_) => 100,
            None => 0,
        };
        let ahead = read(picked[0]);
        let command: Vec<usize> = picked[1..].iter().map(|&n| read(n)).collect();
        (report, (ahead, command, read(BYSTANDER)))
    }
    if restart {
        use crate::storage::device::sim::sim_attached;
        use crate::storage::portable::scripted::ScriptedClock;
        use crate::storage::volume_fixture::{BUFFER, config_for, facts};
        let device = sim_attached(config_for(7), std::rc::Rc::clone(&media), facts(BUFFER));
        let clock = (ScriptedClock::trusted(), 1);
        let started = super::sim_tests::restarted_over(
            &records,
            device,
            clock,
            |storage, volume, control| served_by(storage, volume, control, &picked),
        );
        return Ok(match started {
            Ok((report, answered)) => InFlightRow {
                outcome: MetadataOutcome::Open,
                report,
                answered: Some(answered),
            },
            Err(outcome) => InFlightRow {
                outcome,
                report: (0, 0, 0),
                answered: None,
            },
        });
    }
    let reservation = a_holds_c_registered();
    let mut card = Card::new(c_pair(), &reservation);
    let row = takeover(
        &records,
        &media,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            let outcome = volume.metadata_outcome();
            if outcome != MetadataOutcome::Open {
                let warm = volume.recovery_report().warm;
                let report = (warm.suffix_damage, warm.suffix_tails, warm.suffix_behind);
                return (outcome, report, None);
            }
            live(storage, volume);
            let (report, answered) = served_by(storage, volume, control, &picked);
            (outcome, report, Some(answered))
        },
    );
    let (outcome, report, answered) = row;
    Ok(InFlightRow {
        outcome,
        report,
        answered,
    })
}

#[test]
fn a_journal_command_in_flight_at_its_owner_s_end_reads_as_the_tail_at_its_first_hole_to_the_restarted_owner_and_to_a_successor_for_each_set_of_its_blocks_that_landed()
 {
    use crate::bind::DeviceKind::{Ebs, Hdd, Nvme};
    for kind in [Ebs, Nvme, Hdd] {
        for restart in [true, false] {
            for landed in 0..16_u8 {
                let named = format!("{kind}, restart {restart}, landed {landed:#06b}");
                let row = in_flight_row(kind, landed, restart, false)
                    .unwrap_or_else(|premise| panic!("premise, {named}: {premise}"));
                let hole = landed.trailing_ones() as usize;
                let behind = u64::from((landed >> hole).count_ones());
                assert_eq!(row.outcome, MetadataOutcome::Open, "{named}: {row:?}");
                assert_eq!(row.report, (0, 1, behind), "{named}: {row:?}");
                let command: Vec<usize> = (0..4).map(|at| usize::from(at < hole)).collect();
                assert_eq!(
                    row.answered,
                    Some((1, command, 1)),
                    "the fill of the durable block and the fills ahead of the first hole answer, and the fills \
                     from the hole on miss, {named}: {row:?}"
                );
            }
        }
    }
}

/// The volume's command carries a sealed block and the open block that waited behind the command ahead of it. Where both
/// blocks landed, the start's replay reads the fourth fill's INSERT and no REMOVE of it, and the coverage page alone keeps
/// the version out.
#[test]
fn no_landing_of_a_command_that_took_the_open_block_along_brings_back_the_fill_an_acknowledged_invalidate_named_to_the_owner_or_to_a_successor()
 {
    use crate::bind::DeviceKind::Ebs;
    for restart in [true, false] {
        for landed in 0..4_u8 {
            let named = format!("restart {restart}, landed {landed:#04b}");
            let row = in_flight_row(Ebs, landed, restart, true)
                .unwrap_or_else(|premise| panic!("premise, {named}: {premise}"));
            assert_eq!(row.outcome, MetadataOutcome::Open, "{named}: {row:?}");
            let behind = u64::from(landed == 0b10);
            assert_eq!(row.report, (0, 1, behind), "{named}: {row:?}");
            let third = usize::from(landed & 1);
            assert_eq!(
                row.answered,
                Some((1, vec![1, 1, third, 0], 1)),
                "{named}: {row:?}"
            );
        }
    }
}

/// On `hdd` a sealed block waits for the further blocks of its command. Three fills take the three slots of the
/// pool, so the Headroom stage evicts one member, and the evicted slot stays in flight until the block of its
/// REMOVE is durable. The stage's next call finds no free slot and one in flight and asks the journal, which sends
/// the block with the clock standing; the slot then returns and a fourth fill publishes.
#[test]
fn a_headroom_stage_that_finds_no_free_slot_and_one_in_flight_asks_the_journal_for_the_block_on_hdd()
 {
    use super::super::super::evict_tests::generous;
    let _kind = of_hdd();
    let marks = super::super::config::VolumeWatermarks {
        low_units: 4,
        min_free_slots: 1,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storage = super::sim_tests::storage_of_under(3, [3, 3], marks);
    let buffers = run_arena();
    let mut dev = tenure(&storage, &buffers, 16);
    let sealed = |storage: &Storage<TestPlatform>| {
        storage
            .with_suffix(|log| log.seal())
            .expect("the capture mutex");
    };
    for n in 1..=3 {
        drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
        sealed(&storage);
        settle(&storage, &mut dev.volume, &dev.control);
    }
    serve(&storage);
    let filled = log_ends(&storage);
    assert_eq!(filled.0, filled.1, "premise: each fill's block is durable");
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (domain.free_slots, domain.members),
        (0, 3),
        "premise: {domain:?}"
    );

    let _ = storage.maintain(&mut WorkBudget::new(1 << 20)).unwrap();
    for _ in 0..4 {
        let _ = storage.certify(&mut generous()).unwrap();
        let _ = storage.service(&mut generous()).unwrap();
    }
    for _ in 0..8 {
        tick(&mut dev.volume, &dev.control);
    }
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (domain.free_slots, domain.in_flight, domain.members),
        (0, 1, 2),
        "premise: the stage evicted one member, whose slot awaits its block: {domain:?}"
    );
    let waiting = log_ends(&storage);
    assert_eq!(
        waiting,
        (filled.0 + 1, filled.1),
        "premise: the REMOVE's block is sealed and waits for its command while the clock stands"
    );

    let _ = storage.maintain(&mut WorkBudget::new(1 << 20)).unwrap();
    for _ in 0..8 {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        log_ends(&storage),
        (waiting.0, waiting.0),
        "the stage asked the journal, and the block went with the clock standing"
    );
    for _ in 0..4 {
        let _ = storage.certify(&mut generous()).unwrap();
        let _ = storage.service(&mut generous()).unwrap();
    }
    assert_eq!(storage.domain_report().unwrap().free_slots, 1);
    drop(publish(&storage, &mut dev, &key(4), &[4; 40]).unwrap());
}

/// The stages of one maintenance call that acted: eviction, certification and slot service.
fn stages_that_acted(storage: &Storage<TestPlatform>) -> [bool; 3] {
    let maintained = storage.maintain(&mut WorkBudget::new(1 << 20)).unwrap();
    let super::super::super::Maintained::Open(report) = maintained else {
        panic!("{maintained:?}")
    };
    [
        report.evicted > 0,
        report.certify.ran && report.certify_stall.is_none(),
        report.reclaimed_bytes > 0,
    ]
}

/// Two tenures take one drawn history of publications, invalidations and device ticks. The first caller makes a
/// maintenance call in every turn; the second leaves the call out while `Storage::maintain_due` answers `Settled`.
/// The stages that act are equal in every turn, also in the turns in which removed slots wait for their blocks.
#[test]
fn a_caller_that_asks_the_word_returns_each_removed_slot_in_the_turn_of_a_caller_that_calls_in_every_turn()
 {
    use super::super::super::MaintainDue;
    let marks = super::super::config::VolumeWatermarks {
        low_units: 4,
        min_free_slots: 60,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let (mut waited, mut returned, mut calls) = (0u32, 0u32, [0u32; 2]);
    for seed in 0..48 {
        let mut stream = super::super::super::seeded::SplitMix64::new(seed);
        let storages = [1, 1].map(|shards| super::sim_tests::storage_with(shards, Some(marks)));
        let buffers = [arena_with(4, 9), arena_with(4, 9)];
        let mut every = tenure(&storages[0], &buffers[0], 16);
        let mut word = tenure(&storages[1], &buffers[1], 16);
        let mut next = 0u8;
        for turn in 0..96 {
            let act = stream.below(8);
            next += u8::from(act < 2);
            let earlier = 1 + stream.below(u64::from(next.max(1))) as u8;
            for (storage, dev) in storages.iter().zip([&mut every, &mut word]) {
                match act {
                    0 | 1 => drop(publish(storage, dev, &key(next), &[next; 40])),
                    2 => drop(storage.invalidate(&key(earlier), 4, &mut WorkBudget::new(1 << 20))),
                    3 | 4 => tick(&mut dev.volume, &dev.control),
                    _ => {}
                }
            }
            let in_every = stages_that_acted(&storages[0]);
            calls[0] += 1;
            let due = storages[1].maintain_due();
            waited += u32::from(due == MaintainDue::Settled { more_work: true });
            let by_word = match due {
                MaintainDue::Settled { .. } => [false; 3],
                MaintainDue::Now => {
                    calls[1] += 1;
                    stages_that_acted(&storages[1])
                }
            };
            returned += u32::from(in_every[2]);
            assert_eq!(
                by_word, in_every,
                "seed {seed}, turn {turn}, act {act}: the stages that acted, of eviction, certification and slot \
                 service. A word that misses the durable prefix leaves out the call that returns a removed slot"
            );
        }
    }
    assert!(
        waited >= 200 && returned >= 200,
        "premise: the second caller left calls out in {waited} turns in which removed slots waited for their \
         blocks, and slot service returned extents in {returned} turns"
    );
    assert!(
        2 * calls[1] < calls[0],
        "premise: the word leaves out more than half of the calls: {calls:?}"
    );
}

const LONG_BLOCKS: usize = 16;

fn long_tenure<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::super::super::device::BufferArena<TestPlatform>,
) -> Device<'s, 'a> {
    use super::super::super::volume_fixture::LONG_WRITE;
    LONG_WRITE.set((LONG_BLOCKS * IO_UNIT) as u32);
    let dev = tenure(storage, buffers, 64);
    LONG_WRITE.set(0);
    let limits = SuffixLimits {
        flush_ns: 10,
        queue_blocks: 40,
        uncertified: 64,
        ..SUFFIX_LIMITS
    };
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end: 64,
    };
    let mut log = SuffixLog::default();
    assert!(log.open((Crc32c::detect(), shard()), (limits, &layout()), own, 0));
    storage.with_suffix(|current| *current = log).unwrap();
    dev
}

fn long_arena() -> super::super::super::device::BufferArena<TestPlatform> {
    use super::super::super::volume_fixture::MAINTENANCE_LEN;
    MAINTENANCE_LEN.with(|len| len.set((LONG_BLOCKS * IO_UNIT) as u32));
    let buffers = arena_with(4, 9);
    MAINTENANCE_LEN.with(|len| len.set(0));
    buffers
}

fn sent_parts(dev: &mut Device<'_, '_>) -> Vec<super::super::super::device::CommandToken> {
    for _ in 0..8 {
        tick(&mut dev.volume, &dev.control);
        if let Some(parts) = dev.control.long_parts().pop() {
            return parts;
        }
    }
    panic!("the journal's long command reached the device");
}

fn quarters(at: u64) -> Vec<(u64, u32)> {
    (0..4).map(|part| (at + 4 * part, 4)).collect()
}

#[test]
fn a_journal_command_of_sixteen_blocks_on_hdd_goes_as_four_parts_and_only_the_last_part_s_end_moves_the_durable_end()
 {
    let _kind = of_hdd();
    let _region = super::sim_tests::regioned(64);
    let storage = storage(1);
    let buffers = long_arena();
    let mut dev = long_tenure(&storage, &buffers);
    storage.platform.ticks(&[Some(1)]);
    for slot in 0..LONG_BLOCKS {
        assert_eq!(sealed_removal(&storage, slot), slot as u64);
    }
    let parts = sent_parts(&mut dev);
    assert_eq!(parts.len(), 4, "one transfer of four blocks a part");
    assert_eq!(delta_commands(&dev.control), quarters(DELTA));
    for part in &parts {
        dev.control.hold(*part);
    }
    let prefix = || (dev.volume.journal_words.prefix).load(std::sync::atomic::Ordering::Acquire);
    for part in [2, 0, 3] {
        dev.control.release(parts[part]);
        for _ in 0..3 {
            tick(&mut dev.volume, &dev.control);
        }
        assert_eq!(log_ends(&storage), (16, 0), "part {part} landed");
        assert_eq!(prefix(), 0, "part {part} landed");
    }
    sealed_removal(&storage, 16);
    for _ in 0..4 {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        delta_commands(&dev.control),
        quarters(DELTA),
        "one command is outstanding until its last part ends"
    );
    dev.control.release(parts[1]);
    settle(&storage, &mut dev.volume, &dev.control);
    assert_eq!(log_ends(&storage), (17, 17));
    assert_eq!(prefix(), 17);
    let mut sent = quarters(DELTA);
    sent.push((DELTA + 16, 1));
    assert_eq!(delta_commands(&dev.control), sent);
    for lsn in 0..17 {
        assert_eq!(block_records(&dev.control, lsn).len(), 1, "LSN {lsn}");
    }
}

#[test]
fn a_planted_refusal_behind_the_first_part_of_a_journal_command_reads_failed_never_written_and_ends_the_metadata()
 {
    use super::super::super::device::{RefusalReason, SubmitRefusal};
    let _kind = of_hdd();
    let _region = super::sim_tests::regioned(64);
    let storage = storage(1);
    let buffers = long_arena();
    let mut dev = long_tenure(&storage, &buffers);
    storage.platform.ticks(&[Some(1)]);
    for slot in 0..LONG_BLOCKS {
        sealed_removal(&storage, slot);
    }
    dev.control.refuse_part(
        1,
        SubmitRefusal {
            reason: RefusalReason::QueueFull,
            code: None,
        },
    );
    let parts = sent_parts(&mut dev);
    assert_eq!(parts.len(), 1, "the device took the first part alone");
    assert_eq!(dev.volume.metadata_outcome(), MetadataOutcome::Open);
    dev.control.hold(parts[0]);
    for _ in 0..4 {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        dev.volume.metadata_outcome(),
        MetadataOutcome::Open,
        "the terminal waits for the part the device took"
    );
    dev.control.release(parts[0]);
    for _ in 0..16 {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        dev.volume.metadata_outcome(),
        MetadataOutcome::MetadataFailed
    );
    assert_eq!(log_ends(&storage), (16, 0), "the durable end stands");
    let prefix = (dev.volume.journal_words.prefix).load(std::sync::atomic::Ordering::Acquire);
    assert_eq!(prefix, 0);
    assert_eq!(
        delta_commands(&dev.control),
        [(DELTA, 4)],
        "the journal sends no block again"
    );
    assert_eq!(
        block_records(&dev.control, 0).len(),
        1,
        "the taken part landed"
    );
    assert_eq!(dev.volume.report.write_errors, 1);
}

#[test]
fn the_bytes_of_a_journal_command_on_hdd_count_in_the_rate_that_sets_the_hold() {
    use super::super::pace::{HOLD_NEAR_FULL, HOLD_WRITES, Pace};
    const BYTES: u64 = (LONG_BLOCKS * IO_UNIT) as u64;
    let _kind = of_hdd();
    let _region = super::sim_tests::regioned(64);
    for (counted, hold) in [(BYTES, HOLD_NEAR_FULL), (BYTES + 1, HOLD_WRITES)] {
        let storage = storage(1);
        let buffers = long_arena();
        let mut dev = long_tenure(&storage, &buffers);
        storage.platform.ticks(&[Some(1)]);
        for slot in 0..LONG_BLOCKS {
            sealed_removal(&storage, slot);
        }
        dev.volume.pace = Pace::at(Some(4 * counted));
        dev.volume.begin_write_turn(8, 0);
        settle(&storage, &mut dev.volume, &dev.control);
        assert_eq!(
            delta_commands(&dev.control),
            quarters(DELTA),
            "premise: one command of sixteen blocks"
        );
        dev.volume.begin_write_turn(8, Pace::WINDOW_US);
        assert_eq!(dev.volume.pace.hold(), hold, "{counted} bytes a window");
    }
}

#[test]
fn a_part_of_a_journal_command_that_posts_an_error_fails_the_command_and_its_blocks_go_again_from_the_same_start()
 {
    let _kind = of_hdd();
    let _region = super::sim_tests::regioned(64);
    let storage = storage(1);
    let buffers = long_arena();
    let mut dev = long_tenure(&storage, &buffers);
    storage.platform.ticks(&[Some(1)]);
    for slot in 0..LONG_BLOCKS {
        sealed_removal(&storage, slot);
    }
    let parts = sent_parts(&mut dev);
    dev.control
        .fault(parts[1], Fault::Status(DeviceStatus::Kernel(-5)));
    settle(&storage, &mut dev.volume, &dev.control);
    let sent = delta_commands(&dev.control);
    assert_eq!(sent[..4], quarters(DELTA)[..]);
    assert_eq!(
        sent[4].0, DELTA,
        "the resend starts at the failed command's first block"
    );
    assert_eq!(log_ends(&storage), (16, 16));
    assert_eq!(dev.volume.metadata_outcome(), MetadataOutcome::Open);
}

/// How the entry of the refill history leaves and where its removal's block stands when its key is filled again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refilled {
    /// The entry is evicted, and the device holds the write of the REMOVE's block through the refill and the loss.
    OffDevice,
    /// The entry is evicted, and the REMOVE's block persists ahead of the refill.
    Durable,
    /// The entry is evicted, and the device holds the write of the REMOVE's block while the refill's publication
    /// asks. The publication keeps the fill, the block then persists, and the same fill is published again.
    InTheWait,
}

/// What one refill history showed, in plain values that the tests judge once the fixtures are gone.
#[derive(Debug)]
struct RefillSeen {
    /// Whether the eviction's victim was the entry.
    evicted: bool,
    /// The refusal of the refill's publication, `None` where it published.
    refused: Option<FillPublishError>,
    /// What a reader of the tenure read of the key behind the refill and ahead of the loss.
    ahead: Option<Vec<u8>>,
    /// At the loss: whether the REMOVE's block was the one command the device held, and whether the media's unit
    /// of that block held zero bytes alone, as fresh media do.
    held: bool,
    absent: bool,
    /// What the successor's read of the key answered behind its warm load.
    behind: Option<Vec<u8>>,
    /// The bytes of the entry's first version and of the refill.
    older: Vec<u8>,
    newer: Vec<u8>,
}

/// The refill history. Its rule: no read behind a loss of the host answers a version older than one that a client
/// could read ahead of it, where the older one left by a removal that is not on the device. The model
/// `quint/preserve.qnt` keeps the rule by refusing a fill of a key whose evicted entry has a pending tombstone, and
/// the trace `refillNeitherLanded` of `quint/suffix.qnt` is this history below the volume.
///
/// 1. A tenure over an open suffix publishes a checkpoint of a bystander through the store double, then publishes
///    the entry with its first bytes. The entry's INSERT block persists.
/// 2. The entry is evicted. Under `OffDevice` the write of the REMOVE's block is submitted and held at the
///    device, so the removal is a record in the journal's memory alone; under `Durable` the block persists.
///    A read of the key misses.
/// 3. A client fills the key again with other bytes under a later version. The history keeps what the publication
///    answered.
/// 4. A reader of the tenure reads the key.
/// 5. The host is lost: the device is dropped with no quiesce, so a held write never lands.
/// 6. The standby takes the volume over, loads warm from the store double's record and reads the key.
fn refill_history(road: Refilled) -> RefillSeen {
    use super::super::super::evict::Commit;
    use super::super::super::evict_tests::generous;
    use super::super::super::publication::Kept;
    use super::super::super::publication_tests::{admit, payload};
    use super::super::super::publish_tests::{TRIES, budget};
    use super::super::super::volume_fixture::receive_all;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let media = dev.control.shared_media();
    let session = predecessor_session().get();
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let records = shard_store_with(named(), false, 4, (0, &[own]));
    let turns = |dev: &mut Device<'_, '_>| (0..4).for_each(|_| tick(&mut dev.volume, &dev.control));

    // Step 1.
    let _resident = publish(&storage, &mut dev, &key(BYSTANDER), &[BYSTANDER; 40]).unwrap();
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    let mut host = client(&records);
    let read = host
        .read::<ShardRecord>(super::super::super::store::Key::Shard(shard()))
        .unwrap();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
    entry_cap::publish_pass(
        &storage,
        &mut dev,
        (&mut host, &mut possible),
        (&read, Own::of(read.value()), Some(named())),
        (session, counter),
    );
    let (older, newer) = ([ENTRY; 40], [OTHER; 40]);
    let lease = publish(&storage, &mut dev, &key(ENTRY), &older).unwrap();
    let id = lease.id();
    drop(lease);
    drop(publish(&storage, &mut dev, &key(NEWEST), &[NEWEST; 40]).unwrap());
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let lsn = log(&storage).1;

    // Step 2.
    let victim = (0..4).find_map(|_| {
        match storage
            .evict_step(&mut generous(), |_, _| true)
            .unwrap()
            .commit
        {
            Some(Commit::Evicted { victim, .. }) => Some(victim),
            _ => None,
        }
    });
    let token = match road {
        Refilled::OffDevice | Refilled::InTheWait => {
            let token = first_write(&mut dev, lsn);
            if let Some(token) = token {
                dev.control.hold(token);
            }
            token
        }
        Refilled::Durable => {
            settle(&storage, &mut dev.volume, &dev.control);
            None
        }
    };
    serve(&storage);
    turns(&mut dev);
    assert_eq!(
        served(&storage, &mut dev.volume, &dev.control, &key(ENTRY)),
        None,
        "premise: behind the eviction the key misses"
    );

    // Step 3. The held write stays outstanding through the refill, so the volume's ticks drive the fill's write
    // to its terminal.
    let attempt = storage
        .begin_fill(&key(ENTRY), CacheVersion(1), TRIES, &mut budget())
        .expect("premise: the fill of the evicted key begins");
    let admitted = admit(&storage, 4, newer.len());
    let mut fill = attempt
        .reserve_storage(admitted, Some(4), Some(newer.len()), TRIES, &mut budget())
        .expect("premise: the fill reserves");
    let stream = payload(&key(ENTRY), &newer);
    receive_all(&mut fill, &mut dev.volume, &dev.control, &stream, 4096);
    turns(&mut dev);
    let refused = match road {
        Refilled::InTheWait => {
            let (mut kept, expiry) = (Kept::Nothing, (u64::MAX, None));
            let waits = fill
                .publish_keeping(&mut dev.volume, expiry, TRIES, &mut budget(), &mut kept)
                .err();
            assert_eq!(
                (waits, kept == Kept::Fill),
                (Some(FillPublishError::History(SuffixShort::Room)), true),
                "while the REMOVE's block is not durable, the publication keeps the fill with a record's refusal"
            );
            assert_eq!(
                served(&storage, &mut dev.volume, &dev.control, &key(ENTRY)),
                None,
                "a kept fill is readable by nobody"
            );
            dev.control
                .release(token.expect("premise: the REMOVE's block was submitted"));
            settle(&storage, &mut dev.volume, &dev.control);
            fill.publish_keeping(&mut dev.volume, expiry, TRIES, &mut budget(), &mut kept)
                .err()
        }
        Refilled::OffDevice | Refilled::Durable => fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .err(),
    };
    serve(&storage);
    if road != Refilled::OffDevice {
        settle(&storage, &mut dev.volume, &dev.control);
    } else {
        turns(&mut dev);
    }

    // Step 4.
    let ahead = served(&storage, &mut dev.volume, &dev.control, &key(ENTRY));

    // Step 5.
    let held = match dev.control.held()[..] {
        [command] => Some(command.token) == token && !command.moved,
        _ => false,
    };
    drop(dev);
    let absent = {
        let media = media.borrow();
        let block = (DELTA + lsn) as usize * IO_UNIT;
        media[block..block + IO_UNIT].iter().all(|byte| *byte == 0)
    };

    // Step 6.
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    let behind = takeover(
        &records,
        &media,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            read_or_miss(&mut reader, volume, control, &key(ENTRY))
        },
    );
    RefillSeen {
        evicted: victim == Some(id),
        refused,
        ahead,
        held,
        absent,
        behind,
        older: bytes(&key(ENTRY), &older),
        newer: bytes(&key(ENTRY), &newer),
    }
}

/// The eviction's REMOVE is not on the device when its key is filled again and the host is lost. Whatever the
/// fill's publication answered, a reader that read the refill ahead of the loss is not answered the evicted
/// version behind it. A fill that did not publish left the key a miss ahead of the loss.
#[test]
fn no_read_behind_a_lost_host_answers_the_version_an_eviction_not_on_the_device_removed_once_a_reader_read_its_refill()
 {
    let seen = refill_history(Refilled::OffDevice);
    assert!(
        seen.evicted && seen.held && seen.absent,
        "premise: the entry was evicted, and at the loss its REMOVE's block is the one command the device holds \
         and is not on the media: {seen:?}"
    );
    match seen.refused {
        None => assert_eq!(
            seen.ahead.as_ref(),
            Some(&seen.newer),
            "a published refill is what the tenure's reader reads: {seen:?}"
        ),
        Some(_) => assert_eq!(
            seen.ahead, None,
            "a refill that did not publish leaves the key a miss: {seen:?}"
        ),
    }
    assert!(
        !(seen.ahead.as_ref() == Some(&seen.newer) && seen.behind.as_ref() == Some(&seen.older)),
        "a reader read the refill ahead of the loss of the host, and the read behind it answers the version that \
         the eviction removed: {seen:?}"
    );
}

/// The sibling with the fault left out: the REMOVE's block persists ahead of the refill, so nothing holds the fill
/// back. It publishes, its record persists, and the readers ahead of the loss and behind it read the refill.
#[test]
fn a_fill_behind_an_eviction_whose_block_is_durable_publishes_and_its_readers_read_it_ahead_of_the_loss_and_behind_it()
 {
    let seen = refill_history(Refilled::Durable);
    assert!(
        seen.evicted && !seen.held && !seen.absent,
        "premise: the entry was evicted and its REMOVE's block is on the media: {seen:?}"
    );
    assert_eq!(
        seen.refused, None,
        "a fill whose key's former entry has a durable removal is held back by nothing: {seen:?}"
    );
    assert_eq!(
        (seen.ahead.as_ref(), seen.behind.as_ref()),
        (Some(&seen.newer), Some(&seen.newer)),
        "{seen:?}"
    );
}

/// The wait between the two: the REMOVE's block is not durable when the publication of the refill asks, so the
/// publication keeps the fill and no reader reads it. Once the block persists, the same fill publishes, its record
/// persists, and the readers ahead of the loss and behind it read the refill. A cure that refuses the fill, or one
/// whose kept fill cannot publish behind the block, fails here.
#[test]
fn a_fill_kept_for_an_eviction_whose_block_is_not_durable_publishes_once_the_block_persists_and_its_readers_read_it_ahead_of_the_loss_and_behind_it()
 {
    let seen = refill_history(Refilled::InTheWait);
    assert!(
        seen.evicted && !seen.held && !seen.absent,
        "premise: the entry was evicted and its REMOVE's block is on the media at the loss: {seen:?}"
    );
    assert_eq!(
        seen.refused, None,
        "the kept fill publishes once its key's removal is durable: {seen:?}"
    );
    assert_eq!(
        (seen.ahead.as_ref(), seen.behind.as_ref()),
        (Some(&seen.newer), Some(&seen.newer)),
        "{seen:?}"
    );
}

/// The history of
/// `no_read_behind_a_lost_host_answers_the_version_an_eviction_not_on_the_device_removed_once_a_reader_read_its_refill`
/// by another road: `Storage::invalidate` removes the entry, and no coverage write of it is committed, so the
/// INVALIDATE was not acknowledged. Returns what a reader of the tenure read of the key ahead of the loss and what
/// the successor's read answered, and the bytes of the former version and of the newer one.
fn fill_behind_an_unacknowledged_invalidate() -> ([Option<Vec<u8>>; 2], [Vec<u8>; 2]) {
    use super::super::super::publication_tests::{admit, payload};
    use super::super::super::publish_tests::{TRIES, budget};
    use super::super::super::volume_fixture::receive_all;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let media = dev.control.shared_media();
    let session = predecessor_session().get();
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let records = shard_store_with(named(), false, 4, (0, &[own]));
    let turns = |dev: &mut Device<'_, '_>| (0..4).for_each(|_| tick(&mut dev.volume, &dev.control));

    let _resident = publish(&storage, &mut dev, &key(BYSTANDER), &[BYSTANDER; 40]).unwrap();
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    let mut host = client(&records);
    let read = host
        .read::<ShardRecord>(super::super::super::store::Key::Shard(shard()))
        .unwrap();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
    entry_cap::publish_pass(
        &storage,
        &mut dev,
        (&mut host, &mut possible),
        (&read, Own::of(read.value()), Some(named())),
        (session, counter),
    );
    let older = [ENTRY; 40];
    drop(publish(&storage, &mut dev, &key(ENTRY), &older).unwrap());
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let lsn = log(&storage).1;

    let removed = storage.invalidate(&key(ENTRY), 4, &mut WorkBudget::new(1 << 20));
    assert!(
        removed.unwrap().removed.is_some(),
        "premise: the invalidation removes the entry"
    );
    let token = first_write(&mut dev, lsn).expect("premise: the REMOVE's block is submitted");
    dev.control.hold(token);
    serve(&storage);
    turns(&mut dev);
    assert_eq!(
        served(&storage, &mut dev.volume, &dev.control, &key(ENTRY)),
        None,
        "premise: behind the invalidation the key misses"
    );

    let newer = [OTHER; 40];
    let attempt = storage
        .begin_fill(&key(ENTRY), CacheVersion(1), TRIES, &mut budget())
        .expect("premise: the fill of a version above the interval is admitted");
    let admitted = admit(&storage, 4, newer.len());
    let mut fill = attempt
        .reserve_storage(admitted, Some(4), Some(newer.len()), TRIES, &mut budget())
        .expect("premise: the fill reserves");
    let stream = payload(&key(ENTRY), &newer);
    receive_all(&mut fill, &mut dev.volume, &dev.control, &stream, 4096);
    turns(&mut dev);
    drop(fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget()));
    serve(&storage);
    turns(&mut dev);

    let ahead = served(&storage, &mut dev.volume, &dev.control, &key(ENTRY));
    let readable = ahead == Some(bytes(&key(ENTRY), &newer));

    let durable = (dev.volume.journal_words.prefix).load(std::sync::atomic::Ordering::Acquire);
    let held = match dev.control.held()[..] {
        [command] => command.token == token && !command.moved,
        _ => false,
    };
    assert!(
        !readable || (held && durable <= lsn),
        "premise: where the newer bytes were readable, at the loss the removal's block is the one command the \
         device holds, and the durable prefix {durable} ends at or below its LSN {lsn}"
    );
    drop(dev);
    {
        let media = media.borrow();
        let block = (DELTA + lsn) as usize * IO_UNIT;
        assert!(
            !readable || media[block..block + IO_UNIT].iter().all(|byte| *byte == 0),
            "premise: the removal's block is not on the media"
        );
    }

    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    let behind = takeover(
        &records,
        &media,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            read_or_miss(&mut reader, volume, control, &key(ENTRY))
        },
    );
    (
        [ahead, behind],
        [bytes(&key(ENTRY), &older), bytes(&key(ENTRY), &newer)],
    )
}

#[test]
fn no_read_behind_a_lost_host_answers_the_version_an_unacknowledged_invalidate_not_on_the_device_removed_once_a_reader_read_its_refill()
 {
    let ([ahead, behind], [older, newer]) = fill_behind_an_unacknowledged_invalidate();
    assert!(
        !(ahead == Some(newer) && behind == Some(older)),
        "a reader read the refill ahead of the loss of the host, and the read behind it answers the version that \
         the invalidation removed"
    );
}
#[path = "cut_identity_tests.rs"]
mod cut_identity;
