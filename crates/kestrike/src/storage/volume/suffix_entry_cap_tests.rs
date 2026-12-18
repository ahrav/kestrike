//! Warm takeovers of a volume whose records layout has an entry cap `N_max` below the slot count of the tenure's
//! pool. The property is the retention rule `a retained entry outside every damage set was lost on host loss`
//! (`net/world_tests/narrate/rules.rs`): no recorded publication leaves a stored record whose replay rebuilds a set
//! past the entry cap, which no warm load admits.
//!
//! The volume's records layout holds checkpoint slots of two units, so its entry cap `N_max` is the 41 entries of
//! one data unit, below the 64 slots of the tenure's pool. Each history is a cold first tenure and a chain of warm
//! successors over the same media and the same stored shard record. A tenure lets every write land and is lost; its
//! successor bumps `E` and attaches warm. Each history asserts one thing: every key whose fill a tenure
//! acknowledged, that no tenure removed, that no coverage holds and that no faulted read touched, serves its exact
//! bytes from the last successor, whose warm load ended `Open`. A fill that a tenure refuses is not counted.
//!
//! Each of these histories attempts a fill that would push the record past its entry cap.
//! - In the first tenure: 41 fills, a checkpoint of them, the suffix opens, one more fill.
//! - During the first pass in the first tenure: the capture pass starts after 41 fills and the tenure acknowledges
//!   the fill of key 42, an unrecorded insertion that releases the pass. A replacement pass refuses
//!   `TooManyEntries` while the membership of 42 lies past the cap, so no checkpoint omits key 42.
//! - During a second pass in the first tenure: the first pass starts after 39 fills, the tenure acknowledges the
//!   fills of keys 40 and 41, which release it, and publishes a replacement pass whose checkpoint holds the 41
//!   members. The suffix opens, a second pass starts, the tenure attempts the fill of key 42 while it is in flight,
//!   and publishes the pass, whose checkpoint holds the 41 members at its cut. The insert of key 42 would be that
//!   record's 42nd entry.
//! - In a successor, beside an entry its load omitted: the first tenure publishes a checkpoint of 41 fills. The
//!   second tenure attaches under a fenced coverage that holds version 0 of one checkpoint key, so it serves 40 keys
//!   while a replay of its record rebuilds 41 entries. It opens its suffix and attempts the fill of one new key in a
//!   slot and a unit the omitted entry never held.
//! - The successor runs one suffix store step using the first tenure's starting read. The step returns
//!   `WriteRefused::Tenure`, and the successor then attempts the fill.
//! - In a successor, behind a block its load misread: the first tenure publishes a checkpoint of 40 fills, opens its
//!   suffix and acknowledges the fill of key 41, whose record lands in the first block of the suffix. The second
//!   tenure's read of that block gets the simulated device's `Fault::CorruptSuccess`: the command reports success
//!   with other bytes and the media keep the written bytes. Its load takes the block for the unflushed tail, ends
//!   `Open` with 40 entries and reports no damage. It opens its suffix and attempts the fill of one new key in a
//!   slot and a unit that key 41 never held. The third tenure's load meets no fault. Key 41 is not judged from the
//!   second tenure on, because the faulted read was of its record.
//! - The same, where the misread blocks hold a removal before the insert: the first tenure publishes a checkpoint
//!   of 41 fills, opens its suffix, invalidates key 1 and fills key 42, and the two records land in the first two
//!   blocks. The second tenure's reads of both blocks get the fault. Its load restores keys 1 to 41; the tenure
//!   invalidates key 1, which the record no longer holds, and attempts the fill of one new key at the count it
//!   restored.
//! - In a successor of fewer slots, behind a block its load misread: tenures of 64, 41 and 64 slots. The first
//!   tenure publishes a checkpoint of 40 fills in slots below 40, opens its suffix and acknowledges the fill of one
//!   more key, which takes a slot past 40 and lands in the first block of the suffix. The second tenure, of 41
//!   slots, misreads that block, restores 40 entries and attempts the fill of one new key into its one free slot,
//!   in a unit the misread fill never held. That history is a known defect and expects its assertion to fail:
//!   the second tenure bounds the replayed set by its own slot count and acknowledges the fill, and the third
//!   tenure's load counts 42 entries and refuses `Entries`, which its control pins.
//! - A successor of fewer slots over a wider writer's history, with no fault: a writer of 64 slots under an entry cap
//!   of 82 records a key in a slot past 40, in its checkpoint or through its suffix, and a successor of 41 slots
//!   refuses the load, `Slot` for the checkpoint and `StaleWrite` for the suffix.
//!
//! The last two histories are known defects of pools of different slot counts on one volume. Each breaks
//! ONE-SLOT-COUNT of `storage::recovery::suffix`, the deployment's obligation, and its test pins the outcome.
//!
//! The histories of the unit capacity, a pool's payload units less its reserve: 65 units under a reserve of one
//! here, so 64. They run a storage whose body cap admits one extent of 16 units, under an entry cap of 82, which
//! covers the pool's 64 slots, so the entry cap refuses none of their fills. In each, the second tenure's load
//! leaves out one entry that the stored record names, of one unit unless the history says otherwise, and the
//! tenure attempts a fill beside its restored entries of one unit each: 16 units beside 48 of them unless the
//! history says otherwise. A later load of that record counts the left-out entry's units again.
//! - Where the load's conversion omitted the entry, for the tenure's coverage, for a live-only pair or for a pair
//!   expired at every later reading, the unit bound of `SuffixLog::past_unit_capacity` charges its units: the tenure
//!   refuses the fill `History` ahead of its acknowledgement, with nothing recorded or published and every claim
//!   returned, and the last successor loads warm and serves every judged key. The same holds for each of two
//!   tenures in a row that load the first tenure's checkpoint, and behind a store step that a foreign read makes
//!   refuse. A removal and an invalidation at the refusing bound are not refused, and the fill then fits. Behind
//!   the store step of the tenure's own checkpoint the bound charges nothing. It charges until that step: a fill
//!   of one unit behind a removal and the fill at the capacity is refused, and so is the fill attempted behind the
//!   tenure's Publish and ahead of the step. An opening of the suffix over the record of that Publish returns the
//!   charge to zero as the step does. The bound counts units and neither
//!   extent rows nor entries: a tenure that restored the wide fill refuses a fill of one unit, a refill at the
//!   bound leaves its incumbent's unit, a refill that grows its member by a unit past the bound is refused, a
//!   removal lowers the membership by the removed member's units, and a
//!   tenure whose load omitted the wide entry refuses a fill of one unit. A control drops the term
//!   (`publication::UNCHARGED`): the tenure acknowledges the fill, and the next load counts 65 units and refuses
//!   `Units`.
//! - Where the entry stands in a suffix block the load misread, a known defect is registered: the bound charges no
//!   such entry, the tenure acknowledges the fill, the next load counts 65 units and refuses `Units` for a limit,
//!   and the fallback of a restarting host, whose load meets no fault, drops the checkpoint. Its test pins that end.
//! - Where an earlier tenure's load omitted the entry and the tenure's own load found it superseded by a fill that
//!   took its unit, a known defect is registered: the tenure's conversion never sees the entry, so the bound
//!   charges nothing; the tenure removes the superseding fill and acknowledges a fill of 16 units, the next load
//!   counts the entry again, 65 units, and refuses `Units` for a limit, and the fallback of a restarting host drops
//!   the checkpoint. Its test pins that end.
//!
//! Beside each of the first two roads, a history with one checkpointed fill fewer ends at the capacity itself: the
//! fill is acknowledged, and the next load counts 64 units, ends `Open` and serves the fill of 16 units with every
//! judged key. One history runs that fill on the same pool under a reserve of two, a unit capacity of 63 below
//! the 64 slots, and the tenure refuses it.
//!
//! The histories of the entry-cap list have siblings that run the same steps and end within the entry cap: 41
//! fills and none after the checkpoint; 40 fills and one through the suffix; a successor that omits an entry and
//! publishes nothing; a successor that publishes a checkpoint of its own members, runs one store step of its
//! suffix and then fills to the cap; a successor whose load misreads the block and which publishes nothing; and,
//! under a layout whose entry cap of 82 covers the 64 slots, a successor that fills before any checkpoint of its
//! own.
//!
//! After 40 fills, the first tenure fills key 41 during capture, which releases the pass, and its replacement pass
//! checkpoints the 41 keys. Replacing key 41 through the suffix keeps the recorded set at the entry cap.
//!
//! After 38 fills, the first tenure fills keys 39 and 40 during capture and checkpoints them through a
//! replacement pass. The fill of key 41 during the second pass brings that pass's record to the entry cap.
//!
//! The first tenure's fills during its first pass follow the comment in `Storage::cut_intact`: a published proof
//! makes the membership recoverable, so a fill acknowledged while the pass is in flight is in the checkpoint that
//! publishes or the pass does not publish. Once an unrecorded change released a pass, a replacement pass holds the
//! suffix required, so a fill or an invalidation attempted while it is in flight refuses `History` before its
//! acknowledgment.
//!
//! One history runs, as `two_extent_tenure` does, on `sequence_storage`, the storage with a sequence arena, under a
//! checkpoint it publishes and a suffix it opens, and holds another property, which `placement_behind_a_close`
//! states: behind `Storage::close` and a slot that service returned under the closed admission, a promised
//! object's placement takes units of the returned extent, its owner is refused `Closed` at the shard hold, the
//! device accepts no write command from the close to the crash, and the successor's warm load restores the removed
//! entry, whose REMOVE never became durable, and serves its exact published bytes.

use super::super::sim_tests::{PREFIX, placed, storage, storage_changed, storage_of};
use super::super::tests::{live, tick, units};
use crate::failover::records::{Layout, NamedCheckpoint, ShardRecord, UNIT_ENTRIES, VolumeRecord};
use crate::failover::restart::tests as restart_tests;
use crate::failover::retire::Target as Own;
use crate::failover::takeover::tests::{c_host, with_c};
use crate::storage::checkpoint::{
    Checkpoint, PossiblyNamed, StagedCheckpoint, SuffixBounds, SuffixLimits, WriteRefused,
    open_suffix, publish, suffix_step,
};
use crate::storage::device::sim::{Fault, Stage};
use crate::storage::device::sim::{Media, media};
use crate::storage::ledger::EngineBudget;
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::portable::scripted::{ScriptedClock, TEST_EARLIEST};
use crate::storage::publication_tests::{filled, publish as fill, reserved};
use crate::storage::publish_tests::key;
use crate::storage::record::Crc32c;
use crate::storage::recovery::capture_tests::{drain, finish};
use crate::storage::recovery::session_at;
use crate::storage::store::Key as StoreKey;
use crate::storage::store::sim::Shared;
use crate::storage::store::{Client, Read, Store, WatermarkLog};
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume::checkpoint::UnitDone;
use crate::storage::volume::journal_tests::position as slot_position;
use crate::storage::volume_fixture::{
    Device, MEDIA, arena_with, attach_under, attach_under_clock, bootstrap, fenced, read_back,
};
use crate::storage::{
    CaptureError, FillPublishError, FillReserveError, InvalidateError, LoadCause, MetadataOutcome,
    ReadStatus, RetireOutcome, ServingAuthority, Storage, WarmSource, WorkBudget,
};

thread_local! {
    /// The entry cap of the layout of the history that runs: 41 unless a test sets another.
    pub(super) static ENTRIES: std::cell::Cell<u32> = const { std::cell::Cell::new(UNIT_ENTRIES as u32) };
    /// The reserve of the pool of [`capacity_storage`] in the history that runs: the fixture's one unit unless a
    /// test sets another.
    static RESERVE: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

/// The records layout of the volume: three checkpoint slots over the fixture's prefix, each of the units its entry
/// cap needs, so under the cap of 41 a slot holds the entries of one data unit; the rest of the prefix is the delta
/// region.
pub(super) fn layout() -> Layout {
    let entries = ENTRIES.with(std::cell::Cell::get);
    Layout {
        units: PREFIX,
        slots: 3,
        slot_units: entries.div_ceil(UNIT_ENTRIES as u32) + 1,
        entries,
    }
}

/// The suffix bounds of every tenure: a block seals at the next delta stage, and a tenure reserves eight blocks, so
/// its recorded changes meet the entry cap and not the reservation.
pub(super) const BOUNDS: SuffixBounds = SuffixBounds {
    limits: SuffixLimits {
        flush_ns: 0,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 16,
    },
    step: 8,
    margin: 1,
};

/// The body the fill of `key(n)` publishes: 40 bytes, and for [`WIDE_KEY`] one unit less than [`WIDE`] units, so
/// that its record, with its header, spans [`WIDE`] units.
fn body(n: u8) -> Vec<u8> {
    let len = match n {
        WIDE_KEY => (WIDE as usize - 1) * crate::storage::IO_UNIT,
        _ => 40,
    };
    vec![n; len]
}

/// The body a growing refill of `key(n)` publishes: one unit of bytes of another value than `body(n)`'s, so that
/// its record, with its header, spans two units.
fn grown(n: u8) -> Vec<u8> {
    vec![!n; crate::storage::IO_UNIT]
}

/// The body a refill of `key(n)` publishes where its history tells the refill's bytes from its incumbent's: the
/// length of `body(n)`, so that its record spans the incumbent's one unit, of another value.
fn changed(n: u8) -> Vec<u8> {
    vec![!n; 40]
}

/// The key of the wide fill. The fixture's `storage` and `storage_of` refuse its body at their body cap, no
/// history fills it on a storage with a sequence arena, and [`keys`] draws none of it. Its placement window holds
/// the slots of keys 20 and 37 and two slots that no fill of keys 1 to 49 takes, so the wide fill takes a slot
/// that no entry of those keys held where the load left out a key other than 20 and 37.
const WIDE_KEY: u8 = 62;

/// The units of the one extent the wide fill holds: its body of one unit less, with its header.
const WIDE: u32 = 16;

/// The fixture's storage, a pool of 65 payload units under a reserve of one, so a unit capacity of 64, under a body
/// cap of [`WIDE`] units, which admits the wide fill as one extent. A history that sets [`RESERVE`] runs the same
/// pool under that reserve.
fn capacity_storage() -> Storage<TestPlatform> {
    let reserve = RESERVE.with(std::cell::Cell::get);
    storage_changed(|config| {
        config.body_cap = WIDE as usize * crate::storage::IO_UNIT;
        config.volume.reserve_units = reserve;
    })
}

/// Where a key is held: a slot, and the device units of that slot's one extent. [`located`] reads it from a
/// pool's slot records and [`stored`] from the records a tenure left on the media.
#[derive(Debug, PartialEq, Eq)]
struct Located {
    slot: usize,
    units: std::ops::Range<u64>,
}

impl Located {
    /// Whether the two placements hold one slot or a common unit.
    fn shares(&self, other: &Self) -> bool {
        let apart = self.units.end <= other.units.start || other.units.end <= self.units.start;
        self.slot == other.slot || !apart
    }
}

/// Where `storage`'s pool holds `key(n)`, read from the pool's slot records: `None` when no resident slot stores
/// the key's fingerprint.
fn located(storage: &Storage<TestPlatform>, n: u8) -> Option<Located> {
    let (_, _, fingerprint) =
        (storage.fingerprint_of(&key(n))).expect("premise: an indexed storage");
    let mut facts = Vec::new();
    (storage.slot_facts_into(&mut facts)).expect("premise: a live pool");
    let slot = (facts.iter()).position(|fact| fact.resident && fact.fingerprint == fingerprint)?;
    let first = facts[slot].device_unit;
    Some(Located {
        slot,
        units: first..first + u64::from(facts[slot].len_units),
    })
}

/// Where the stored record of the tenure that ran over `storage` places `key(n)`, decoded from the media: the
/// entry of that full key among the rows of the checkpoint the store's record names and the inserts of the landed
/// blocks of the record's last suffix, the tenure's own. `None` when neither holds the key. The record names a
/// key of a history at most once, in an entry of one extent.
fn stored(
    storage: &Storage<TestPlatform>,
    (records, medium): (&Shared, &Media),
    n: u8,
) -> Option<Located> {
    use super::super::sim_tests::{checkpoint_entries, range_records};
    use crate::storage::recovery::delta::Record;
    assert_eq!(
        layout(),
        super::super::sim_tests::layout(),
        "premise: the history runs under the layout the fixture's decoders read"
    );
    let record = restart_tests::shard_now(records);
    let named = (record.checkpoint).expect("premise: the record names a checkpoint");
    let own = *(record.ancestry.as_slice().last()).expect("premise: the record names a suffix");
    let (log, durable) = storage
        .with_suffix(|log| (log.recorded(), log.durable()))
        .expect("premise: the capture mutex");
    assert_eq!(
        (own.session, own.start),
        (log.session, log.start),
        "premise: the record's last suffix is the tenure's own"
    );
    let rows = checkpoint_entries(storage, medium, (shard(), named));
    let landed = range_records(&medium.borrow(), own.session, own.start..durable);
    let inserts = landed.into_iter().filter_map(|record| match record {
        Record::Insert(entry) | Record::Replace { new: entry, .. } => Some(entry),
        Record::Remove { .. } => None,
    });
    let mut holding = (rows.into_iter().chain(inserts)).filter(|entry| entry.key == key(n));
    let entry = holding.next()?;
    assert!(
        holding.next().is_none(),
        "premise: the record names key {n} once"
    );
    let [bits] = entry.extents.as_slice() else {
        panic!("premise: the entry of key {n} holds one extent");
    };
    let extent = crate::storage::ExtentLocator::from_bits(*bits);
    let first = storage.pool().descriptor().geometry.metadata_units() + extent.start_unit();
    Some(Located {
        slot: (entry.allocation >> 32) as usize,
        units: first..first + u64::from(extent.len_units()),
    })
}

/// Attempts the fill of `key(n)`, services both shards' fill tables and returns whether the fill was acknowledged.
fn acknowledged<'s>(storage: &'s Storage<TestPlatform>, dev: &mut Device<'s, '_>, n: u8) -> bool {
    attempted(storage, dev, n).is_ok()
}

/// Attempts the fill of `key(n)`, services both shards' fill tables and returns the publication's refusal, `Ok` for
/// an acknowledged fill.
fn attempted<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    n: u8,
) -> Result<(), FillPublishError> {
    attempted_until(storage, dev, n, u64::MAX)
}

/// [`attempted`] for a fill whose live deadline is `deadline` on the storage's monotonic clock; `u64::MAX` is no
/// deadline.
fn attempted_until<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    n: u8,
    deadline: u64,
) -> Result<(), FillPublishError> {
    attempted_with(storage, dev, (n, &body(n)), deadline)
}

/// [`attempted_until`] for a fill of `key(n)` that publishes `body`.
fn attempted_with<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    (n, body): (u8, &[u8]),
    deadline: u64,
) -> Result<(), FillPublishError> {
    let published = published_with(storage, dev, (n, body), deadline);
    serviced(storage);
    published
}

/// Attempts the fill of `key(n)` with `body` and returns the publication's refusal, `Ok` for an acknowledged
/// fill. It runs no service of the fill tables, so the caller reads what the publication itself left claimed.
fn published_with<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    (n, body): (u8, &[u8]),
    deadline: u64,
) -> Result<(), FillPublishError> {
    use crate::storage::publish_tests::{TRIES, budget};
    filled(storage, dev, &key(n), body)
        .publish(&mut dev.volume, deadline, TRIES, &mut budget())
        .map(drop)
}

/// Services both shards' fill tables, as a tenure's owner does behind a fill.
fn serviced(storage: &Storage<TestPlatform>) {
    for shard in 0..2 {
        storage
            .service_fills(
                crate::index::ShardIndex(shard),
                8,
                &mut WorkBudget::new(1 << 20),
            )
            .expect("premise: the fill tables are serviced");
    }
}

/// The lease credits in use and the additional-key claims the index's two shards hold for places that are not yet
/// published. It runs no service, so behind [`published_with`] it reads what the publication left claimed.
fn unserviced(storage: &Storage<TestPlatform>) -> (usize, usize) {
    let credits = (storage.lease_report()).expect("premise: a live storage");
    let index = (0..2)
        .map(|shard| {
            (storage.shard_report(crate::index::ShardIndex(shard)))
                .expect("premise: each of the fixture's two index shards reports")
                .reserved
        })
        .sum();
    (credits.reserved, index)
}

/// Starts a capture pass under the layout's entry cap and returns its counter.
fn start_pass(storage: &Storage<TestPlatform>) -> u32 {
    storage
        .start_capture(layout().entries as usize, true, 1024)
        .expect("premise: the capture pass starts under the layout's entry cap");
    storage
        .pool()
        .capture_lock()
        .expect("premise: the capture mutex")
        .counter()
}

/// Returns `counter`, or the counter of a replacement pass when an unrecorded change released pass `counter`: the
/// released pass ends and a new one starts.
fn replaced(storage: &Storage<TestPlatform>, counter: u32) -> u32 {
    match storage.submit_capture_unit(counter, || ()) {
        Err(CaptureError::Released) => {
            finish(storage, counter).expect("premise: the released pass ends");
            start_pass(storage)
        }
        submitted => {
            assert_eq!(submitted, Ok(()), "premise: the pass in flight can publish");
            counter
        }
    }
}

/// Publishes pass `counter` as a checkpoint of the tenure of `session` and `possible` over the record `read`, whose named
/// checkpoint is `known`: walks the pass, stages the checkpoint, writes and reads back each unit, publishes and
/// ends the pass. Returns the committed record.
///
/// The helper stages its first unit write before any tick, so the caller settles the suffix first: while a sealed
/// or outstanding suffix block waits, the unit write refuses `Busy` and the helper panics at its premise. The
/// helper stages the checkpoint under the `Atomic` block-write verdict, so the volume's metadata area holds that
/// verdict; under another the unit write refuses.
pub(super) fn publish_pass<'s, S: Store, L: WatermarkLog>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    (host, possible): (&mut Client<S, L>, &mut PossiblyNamed),
    (read, own, known): (&Read<ShardRecord>, Own, Option<NamedCheckpoint>),
    (session, counter): (u64, u32),
) -> Read<ShardRecord> {
    let shard = shard();
    let entries = drain(storage);
    let proof = storage
        .cut_intact((shard, session), counter)
        .expect("premise: the pass is publishable");
    let checkpoint = Checkpoint {
        shard,
        session,
        capture: counter,
    };
    let mut stage = StagedCheckpoint::new(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .expect("premise: the checkpoint stages");
    for unit in 0..stage.units().len() as u32 {
        dev.volume
            .stage_unit_write(possible, &mut stage, unit)
            .expect("premise: the unit write stages");
        let done = (0..64).find_map(|_| {
            tick(&mut dev.volume, &dev.control);
            dev.volume.take_unit()
        });
        let slot = stage.slot();
        assert_eq!(
            done,
            Some(UnitDone::Written { slot, unit }),
            "premise: the unit is written"
        );
        dev.volume
            .stage_unit_read(possible, (slot, unit))
            .expect("premise: the read-back stages");
        let done = (0..64).find_map(|_| {
            tick(&mut dev.volume, &dev.control);
            dev.volume.take_unit_for(&mut stage)
        });
        assert_eq!(
            done,
            Some(UnitDone::Read { slot, unit }),
            "premise: the unit reads back"
        );
    }
    let committed = publish(
        host,
        possible,
        read,
        (own, known),
        (&proof, storage.capture_epoch()),
        &mut stage,
    )
    .expect("premise: the pass publishes");
    finish(storage, counter).expect("premise: the published pass ends");
    committed
}

/// Invalidates `key(n)`, services both shards' fill tables and returns whether an entry was removed.
fn invalidated(storage: &Storage<TestPlatform>, n: u8) -> bool {
    let removed = storage
        .invalidate(&key(n), 4, &mut WorkBudget::new(1 << 20))
        .is_ok_and(|done| done.removed.is_some());
    for shard in 0..2 {
        storage
            .service_fills(
                crate::index::ShardIndex(shard),
                8,
                &mut WorkBudget::new(1 << 20),
            )
            .expect("premise: the fill tables are serviced");
    }
    removed
}

fn fresh_records() -> Shared {
    restart_tests::store(
        ShardRecord {
            standby: Some(c_host()),
            ..restart_tests::shard_record(4)
        },
        VolumeRecord {
            layout: layout(),
            ..with_c()
        },
    )
}

/// The first tenure executes these steps in field order around its checkpoint of keys `1..=before`.
#[derive(Clone, Copy, Default)]
pub(super) struct First {
    /// A fill of [`HELD`] is reserved ahead of the first fill and dropped, never published, once the suffix is open:
    /// the checkpoint's members lie above its unit, and the first fill through the suffix takes that unit.
    hole: bool,
    /// The fill of key 1 is published under an untrusted clock reading, so its binding is live-only: its stored
    /// pair is absent and every load omits its entry. Every later fill is published under the fixture's reading.
    live_only: bool,
    /// The fill of key 1 takes the live deadline [`SOON`] in place of none, so its stored pair names a deadline
    /// one millisecond short of [`SOON`] past the earliest bound of the fixture's reading.
    expiring: bool,
    /// The tenure fills [`WIDE_KEY`] behind keys `1..=before`, ahead of its checkpoint, which holds it.
    wide: bool,
    /// While the first capture pass is in flight, the tenure acknowledges fills for this many keys following
    /// `before`. Their insertions are unrecorded and release the pass, so the tenure ends it and publishes a
    /// replacement pass, whose checkpoint holds them.
    unrecorded: u8,
    /// The tenure invalidates this key once its suffix is open.
    removed: Option<u8>,
    /// Through its open suffix, the tenure attempts fills for this many keys following `before`. The first
    /// `min(after, unrecorded)` attempts replace keys filled during the first pass.
    after: u8,
    /// The tenure starts a second capture pass, attempts fills for this many keys following every earlier key
    /// while the pass is in flight, and publishes the pass. Its checkpoint holds every member at its cut.
    second: u8,
}

/// The key of the fill a first tenure with a [`hole`](First::hole) reserves and never publishes.
const HELD: u8 = 51;

/// The live deadline of an [`expiring`](First::expiring) fill on the tenure's monotonic clock, which reads one
/// nanosecond at the fill: the fill's portable lifetime is the whole milliseconds below it.
const SOON: u64 = 10 * super::super::sim_tests::SECOND;

/// The returned keys are every key whose fill the tenure acknowledged and that no invalidation removed.
pub(super) fn first_tenure(before: u8, plan: First) -> (Shared, Media, Vec<u8>) {
    first_tenure_on(&storage(1), before, plan)
}

/// [`first_tenure`] over `storage`, whose pool the caller reads once the tenure is lost.
fn first_tenure_on(
    storage: &Storage<TestPlatform>,
    before: u8,
    plan: First,
) -> (Shared, Media, Vec<u8>) {
    let buffers = arena_with(4, 9);
    let medium = media(MEDIA);
    let session = session_at(3, 3).get();
    let authority = ServingAuthority::fixture_under(session_at(3, 3));
    // The fixture's reading, which a live-only first fill precedes: the clock reads untrusted until it is queued.
    let (clock, script) = ScriptedClock::with_script();
    let trusted = || script.trusted(TEST_EARLIEST, TEST_EARLIEST + 2_000_000);
    if !plan.live_only {
        trusted();
    }
    let (mut volume, control) = attach_under_clock(storage, &buffers, &medium, authority, clock)
        .expect("premise: the cold attach");
    bootstrap(&mut volume, &control);
    let mut dev = Device { volume, control };
    assert_eq!(
        layout().check_floor(),
        Ok(()),
        "premise: the layout is admitted"
    );
    let records = fresh_records();
    let mut host = client(&records);
    let read = host
        .read::<ShardRecord>(StoreKey::Shard(shard()))
        .expect("premise: the shard record reads");
    assert_eq!(
        read.value().checkpoint,
        None,
        "premise: the record names no checkpoint"
    );
    let own = Own::of(read.value());
    let mut possible = PossiblyNamed::new((shard(), session), layout(), None);

    let held = plan.hole.then(|| {
        reserved(storage, &key(HELD), &body(HELD)).expect("premise: the held fill reserves")
    });
    let mut kept = Vec::new();
    for n in 1..=before {
        let deadline = match plan.expiring && n == 1 {
            true => SOON,
            false => u64::MAX,
        };
        assert_eq!(
            attempted_until(storage, &mut dev, n, deadline),
            Ok(()),
            "premise: the fill of key {n} before the checkpoint is acknowledged"
        );
        kept.push(n);
        if plan.live_only && n == 1 {
            // The volume shares one reading among the publications of a millisecond of its monotonic clock, so
            // the clock moves two milliseconds on before the trusted reading serves the next fill.
            trusted();
            storage.platform.ticks(&[Some(2_000_001)]);
        }
    }
    if plan.wide {
        assert!(
            acknowledged(storage, &mut dev, WIDE_KEY),
            "premise: the wide fill before the checkpoint is acknowledged"
        );
        kept.push(WIDE_KEY);
    }
    let counter = start_pass(storage);
    for n in before + 1..=before + plan.unrecorded {
        assert!(
            acknowledged(storage, &mut dev, n),
            "premise: the fill of key {n} while the capture pass is in flight is acknowledged"
        );
        kept.push(n);
    }
    let counter = replaced(storage, counter);
    let committed = publish_pass(
        storage,
        &mut dev,
        (&mut host, &mut possible),
        (&read, own, None),
        (session, counter),
    );
    assert!(
        committed.value().checkpoint.is_some(),
        "premise: the record names the checkpoint"
    );
    let (read, opened) = open_suffix(
        &mut host,
        &mut possible,
        (committed, own),
        (storage, &[]),
        BOUNDS,
    )
    .expect("premise: the tenure's suffix is recorded");
    assert!(opened, "premise: the tenure's suffix log opens");
    drop(held);
    if let Some(n) = plan.removed {
        assert!(
            invalidated(storage, n),
            "premise: the first tenure's invalidation of key {n} removes its entry"
        );
        kept.retain(|&k| k != n);
    }
    for n in before + 1..=before + plan.after {
        if acknowledged(storage, &mut dev, n) && !kept.contains(&n) {
            kept.push(n);
        }
    }
    if plan.second > 0 {
        let named = read.value().checkpoint;
        let counter = start_pass(storage);
        let last = before + plan.unrecorded.max(plan.after);
        for n in last + 1..=last + plan.second {
            if acknowledged(storage, &mut dev, n) {
                kept.push(n);
            }
        }
        // The writes of an acknowledged fill land before the pass stages its units.
        landed(storage, &mut dev);
        publish_pass(
            storage,
            &mut dev,
            (&mut host, &mut possible),
            (&read, own, named),
            (session, counter),
        );
    }
    landed(storage, &mut dev);
    drop(dev);
    (records, medium, kept)
}

/// Ticks the tenure's device until every block of its suffix landed.
fn landed<'s>(storage: &'s Storage<TestPlatform>, dev: &mut Device<'s, '_>) {
    for _ in 0..256 {
        let idle = storage
            .pool()
            .capture_lock()
            .expect("premise: the capture mutex")
            .suffix
            .idle();
        if idle && dev.volume.metadata.delta.is_none() {
            break;
        }
        tick(&mut dev.volume, &dev.control);
    }
    let idle = storage
        .pool()
        .capture_lock()
        .expect("premise: the capture mutex")
        .suffix
        .idle();
    assert!(
        idle && dev.volume.metadata.delta.is_none(),
        "premise: every suffix block of the tenure landed"
    );
}

/// Attempts the fill of `key(n)` at a step of a tenure whose unit bound charges the units its load omitted, and
/// judges that the bound refuses it `History`; `at` names the step. It then lets every write land and runs the
/// pool's service, as an owner does between its operations, so the refused fill's slot and units return ahead of
/// the tenure's later fills.
fn probed<'s>(storage: &'s Storage<TestPlatform>, dev: &mut Device<'s, '_>, n: u8, at: &str) {
    assert_eq!(
        attempted(storage, dev, n),
        Err(FillPublishError::History),
        "a fill {at} is refused ahead of its acknowledgement: the unit bound charges the units the tenure's load \
         omitted until its log is told of a record of the tenure's checkpoint and suffixes alone"
    );
    landed(storage, dev);
    crate::storage::publication_tests::drain(storage);
}

/// What a warm tenure does: the fault of its load, and its steps once the load ended `Open` and its keys were read.
/// A tenure with a step opens its own suffix first.
#[derive(Clone, Copy, Default)]
struct Warm {
    /// The slot count of the tenure's pool and the keys each of its two index shards holds; the fixture's 64
    /// slots of two 32-key shards when `None`.
    slots: Option<(usize, [usize; 2])>,
    /// The warm load misreads this many blocks from the first block of the first tenure's suffix: the first read
    /// command that covers the device unit of each gets the simulator's `Fault::CorruptSuccess`, so the command
    /// reports success with other bytes and the media keep the written bytes.
    misread: u32,
    /// The tenure publishes a checkpoint of its membership and runs one store step of its suffix.
    checkpoint: bool,
    /// With `checkpoint`, the tenure attempts the fill of this key behind its Publish and ahead of the store step,
    /// or of the opening `reopen` runs in its place, where its unit bound still charges the units its load omitted
    /// ([`probed`]).
    unstepped: Option<u8>,
    /// With `checkpoint`, the tenure opens its suffix again (`open_suffix`) over the record its Publish committed,
    /// in place of the store step of its suffix (`suffix_step`): the opening finds the tenure's log open and tells
    /// it what that record names.
    reopen: bool,
    /// One suffix store step uses the first tenure's starting read and refuses `Tenure`.
    foreign_step: bool,
    /// The tenure invalidates this key.
    remove: Option<u8>,
    /// The tenure removes this key by `Storage::remove`, which tells no client and adds no coverage, after `remove`.
    evict: Option<u8>,
    /// Behind the removal of `evict` the tenure runs its pool's service, as an owner does between its operations,
    /// so the removed member's slot and units return to the pool ahead of the tenure's fills.
    serviced: bool,
    /// The tenure attempts the fill of the first key while a fill of the second is reserved and never published,
    /// so the attempted fill takes a slot and a unit the load left free other than the lowest.
    fill: Option<(u8, u8)>,
    /// The tenure attempts the fill of this key with no other fill held, after `fill`.
    alone: Option<u8>,
    /// The fill of `alone` publishes the body of [`grown`], which spans two units, in place of `body(n)`.
    grown: bool,
    /// The fill of `alone` publishes the body of [`changed`], other bytes of the same length, in place of
    /// `body(n)`.
    changed: bool,
    /// The tenure attempts the fill of this key as its last step, behind `alone`, where its unit bound still
    /// charges the units its load omitted ([`probed`]).
    last: Option<u8>,
    /// The suffix damage holes the tenure's load reports.
    damaged: u32,
    /// The tenure runs the storage with a sequence arena of `sequence_storage`, whose pool is fixed, in place of the
    /// fixture's storage; a plan that sets it names no `slots`.
    arena: bool,
    /// The tenure's clock reads the true instant this many nanoseconds after `TEST_EARLIEST`, with its earliest
    /// bound the first span under it and its latest bound the second span over it; the fixture's reading when
    /// `None`.
    wall: Option<(u64, (u64, u64))>,
    /// The blocks the tenure's suffix reserves at a time, in place of the eight of [`BOUNDS`]: a chain of tenures
    /// that each open a suffix over one checkpoint stays within the layout's delta region under a smaller one.
    reserve: Option<u64>,
    /// The tenure is judged to serve this key by the bytes of [`changed`], which an earlier tenure's refill
    /// published, in place of `body(n)`.
    serves: Option<u8>,
}

/// How a warm tenure ended: the outcome of its load and the loss record of its report, which counts the entries the
/// load installed, the keys it does not serve, those of them its lookup did not find, whether its invalidation and
/// its removal each removed an entry, whether its fill was acknowledged, the refusal of a fill that was not, and,
/// for the fill it attempted alone, what the publication left claimed ahead of any service ([`unserviced`]).
#[derive(Debug)]
struct Tenure {
    outcome: MetadataOutcome,
    report: crate::storage::volume::report::WarmReport,
    lost: Vec<u8>,
    missing: Vec<u8>,
    removed: bool,
    evicted: bool,
    published: bool,
    refusal: Option<FillPublishError>,
    unserviced: Option<(usize, usize)>,
}

/// The device unit of the first block of the first tenure's suffix: the first unit behind the checkpoint slots.
fn first_block() -> u32 {
    crate::failover::records::FIRST_SLOT_UNIT as u32 + layout().slots * layout().slot_units
}

/// A warm tenure of session `(3, e)`, whose fenced coverage holds version 0 of each key of `covered`: it bumps `E`
/// and attaches a fresh storage over `medium` with the warm source of the stored record, under the read fault of
/// `plan`. The storage is the fixture's, or the one `plan` names by its `slots` or its `arena`. `lost` is each of
/// `keys` that misses or serves other bytes than its fill published when the load ended
/// `Open`, every key otherwise, and `missing` is each key of `lost` that no lookup found: one whose lookup ended
/// `Missing`, and every key of a load that did not end `Open`. A tenure whose load ended `Open` then runs the steps
/// of `plan` in the order of its fields and lets every write land.
fn warm_tenure(
    records: &Shared,
    medium: &Media,
    (e, covered): (u32, &[u8]),
    keys: &[u8],
    plan: Warm,
) -> Tenure {
    let storage = if plan.arena {
        assert!(
            plan.slots.is_none(),
            "premise: a plan names the storage with a sequence arena or a pool of slots, and not both"
        );
        super::super::sim_tests::sequence_storage()
    } else {
        plan.slots
            .map_or_else(|| storage(1), |(slots, shards)| storage_of(slots, shards))
    };
    let plan = Warm {
        slots: None,
        arena: false,
        ..plan
    };
    warm_tenure_on(&storage, (records, medium), (e, covered), keys, plan)
}

/// [`warm_tenure`] over `storage`, a fresh storage whose pool the caller reads once the tenure is lost. The caller
/// chose the storage, so `plan` names none by its `slots` or its `arena`.
fn warm_tenure_on(
    storage: &Storage<TestPlatform>,
    (records, medium): (&Shared, &Media),
    (e, covered): (u32, &[u8]),
    keys: &[u8],
    plan: Warm,
) -> Tenure {
    assert!(
        plan.slots.is_none() && !plan.arena,
        "premise: the tenure runs the caller's storage, and its plan names no other"
    );
    let mut host = client(records);
    let read = host
        .read::<ShardRecord>(StoreKey::Shard(shard()))
        .expect("premise: the shard record reads");
    host.bump(&read)
        .expect("premise: the successor's bump of E");
    let read = host
        .read::<ShardRecord>(StoreKey::Shard(shard()))
        .expect("premise: the shard record reads");
    let covered: Vec<[u8; 32]> = covered.iter().map(|&n| key(n)).collect();
    let mut authority = ServingAuthority::fixture_under(session_at(3, e));
    authority.warm = WarmSource::new(
        read.value(),
        layout(),
        authority.session(),
        &fenced(&covered),
    )
    .map(Box::new);
    assert!(
        authority.warm.is_some(),
        "premise: the record mints a warm source"
    );
    let buffers = arena_with(4, 9);
    let clock = match plan.wall {
        Some((truth, bounds)) => super::super::sim_tests::wall(truth, bounds),
        None => ScriptedClock::trusted(),
    };
    let (mut volume, control) = attach_under_clock(storage, &buffers, medium, authority, clock)
        .expect("premise: the warm attach");
    let mut misread: Vec<u32> = (first_block()..first_block() + plan.misread).collect();
    for _ in 0..1024 {
        if !volume.readiness().initializing() {
            break;
        }
        if !misread.is_empty() {
            let ready = control.ready(Stage::Execute);
            for (candidate, token) in control.candidates(Stage::Execute).iter().zip(ready) {
                // A read command: the opcode, the first unit and the count of 512-byte blocks.
                let bytes = candidate.0;
                let units = u32::from(u16::from_be_bytes([bytes[11], bytes[12]])) / 8;
                let start = u32::from_be_bytes([0, bytes[13], bytes[14], bytes[15]]);
                let covered = |unit: &u32| start <= *unit && *unit < start + units;
                if bytes[10] == 0 && misread.iter().any(covered) {
                    control.fault(token, Fault::CorruptSuccess);
                    misread.retain(|unit| !covered(unit));
                }
            }
        }
        tick(&mut volume, &control);
    }
    assert_eq!(
        misread,
        Vec::<u32>::new(),
        "premise: the warm load read the device units of its faults"
    );
    let outcome = volume.metadata_outcome();
    let report = volume.recovery_report().warm;
    assert_eq!(
        (
            report.failed_units,
            report.unread_units,
            report.suffix_damage,
            report.suffix_unread,
            report.suffix_dropped
        ),
        (0, 0, plan.damaged, 0, 0),
        "premise: the load reports no damage outside the suffix damage the plan expects: {report:?}"
    );
    let mut tenure = Tenure {
        outcome,
        report,
        lost: keys.to_vec(),
        missing: keys.to_vec(),
        removed: false,
        evicted: false,
        published: false,
        refusal: None,
        unserviced: None,
    };
    if outcome != MetadataOutcome::Open {
        return tenure;
    }
    live(storage, &mut volume);
    let mut reader = storage.register().expect("premise: a reader registers");
    tenure.lost.clear();
    tenure.missing.clear();
    for &n in keys {
        let published = match plan.serves == Some(n) {
            true => changed(n),
            false => body(n),
        };
        let expected: Vec<u8> = key(n)[..4].iter().chain(&published).copied().collect();
        let served = match lookup(&mut reader, &key(n), 4) {
            Ok(lease) => {
                let delivered = read_back(&mut volume, &control, &lease);
                (delivered.status == ReadStatus::Complete).then_some(delivered.bytes)
            }
            Err(LookupError::Missing) => {
                tenure.missing.push(n);
                None
            }
            Err(other) => panic!("premise: the lookup of key {n} ends {other:?}"),
        };
        if served != Some(expected) {
            tenure.lost.push(n);
        }
    }
    drop(reader);
    let idle = [plan.remove, plan.evict, plan.alone, plan.last]
        .iter()
        .all(Option::is_none)
        && plan.fill.is_none();
    if !plan.checkpoint && !plan.foreign_step && idle {
        return tenure;
    }
    let named = (read.value().checkpoint).expect("premise: the record names a checkpoint");
    let ends = volume.certified().unwrap_or_default();
    let bounds = SuffixBounds {
        step: plan.reserve.unwrap_or(BOUNDS.step),
        ..BOUNDS
    };
    let session = volume.authority.session().get();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named));
    let own = Own::of(read.value());
    let (read, opened) = open_suffix(
        &mut host,
        &mut possible,
        (read, own),
        (storage, &ends),
        bounds,
    )
    .expect("premise: the successor's suffix is recorded");
    assert!(opened, "premise: the successor's suffix log opens");
    let mut dev = Device { volume, control };
    if plan.checkpoint {
        let counter = start_pass(storage);
        let committed = publish_pass(
            storage,
            &mut dev,
            (&mut host, &mut possible),
            (&read, own, Some(named)),
            (session, counter),
        );
        assert_eq!(
            committed.value().checkpoint.map(|named| named.session),
            Some(session),
            "premise: the record names the successor's checkpoint"
        );
        if let Some(n) = plan.unstepped {
            let at = match plan.reopen {
                true => "behind the tenure's Publish and ahead of the opening over its record",
                false => "behind the tenure's Publish and ahead of the store step of its suffix",
            };
            probed(storage, &mut dev, n, at);
        }
        if plan.reopen {
            let again = (committed, own);
            let (_, opened) =
                open_suffix(&mut host, &mut possible, again, (storage, &ends), bounds)
                    .expect("premise: the opening over the record of the tenure's own Publish");
            assert!(
                !opened,
                "premise: the opening finds the tenure's log open and opens none"
            );
        } else {
            let (stepped, _) =
                suffix_step(&mut host, &mut possible, (committed, own), storage, bounds);
            stepped.expect("premise: the suffix's store step");
        }
    }
    if plan.foreign_step {
        let foreign = client(&fresh_records())
            .read::<ShardRecord>(StoreKey::Shard(shard()))
            .expect("premise: the first tenure's starting record reads");
        assert_eq!(
            (
                foreign.value().checkpoint,
                foreign.value().ancestry.as_slice()
            ),
            (None, &[][..]),
            "premise: the foreign read names neither a checkpoint nor a suffix"
        );
        let (stepped, _) = suffix_step(&mut host, &mut possible, (foreign, own), storage, bounds);
        assert_eq!(
            stepped.err(),
            Some(WriteRefused::Tenure),
            "premise: the store step refuses the read of another tenure"
        );
    }
    if let Some(n) = plan.remove {
        tenure.removed = invalidated(storage, n);
        landed(storage, &mut dev);
    }
    if let Some(n) = plan.evict {
        use crate::storage::publish_tests::{TRIES, budget};
        let entry = {
            let mut reader = storage.register().expect("premise: a reader registers");
            (lookup(&mut reader, &key(n), 4).expect("premise: the removed key is served")).id()
        };
        let removed = storage.remove(&key(n), entry, TRIES, &mut budget());
        tenure.evicted = removed == Ok(RetireOutcome::Recorded);
        landed(storage, &mut dev);
        if plan.serviced {
            crate::storage::publication_tests::drain(storage);
        }
    }
    if let Some((new, held)) = plan.fill {
        let unpublished =
            reserved(storage, &key(held), &body(held)).expect("premise: the held fill reserves");
        let attempt = attempted(storage, &mut dev, new);
        (tenure.published, tenure.refusal) = (attempt.is_ok(), attempt.err());
        drop(unpublished);
        landed(storage, &mut dev);
    }
    if let Some(n) = plan.alone {
        let body = match (plan.grown, plan.changed) {
            (true, _) => grown(n),
            (false, true) => changed(n),
            (false, false) => body(n),
        };
        let attempt = published_with(storage, &mut dev, (n, &body), u64::MAX);
        tenure.unserviced = Some(unserviced(storage));
        serviced(storage);
        (tenure.published, tenure.refusal) = (attempt.is_ok(), attempt.err());
        landed(storage, &mut dev);
    }
    if let Some(n) = plan.last {
        probed(storage, &mut dev, n, "behind the tenure's earlier steps");
    }
    drop(dev);
    tenure
}

/// The history of an omitted entry: a first tenure that publishes a checkpoint of `before` fills, a second tenure
/// whose coverage holds key 1 and which runs `plan`, and a third tenure under the same coverage. Returns the entry
/// cap, the keys the two tenures acknowledged and the coverage does not hold, and the third tenure.
fn covered_successor(before: u8, plan: Warm) -> (u8, Vec<u8>, Tenure) {
    let cap = layout().entries as u8;
    let (records, medium, kept) = first_tenure(before, First::default());
    assert_eq!(kept.len(), usize::from(before), "premise: {before} fills");
    let mut kept: Vec<u8> = kept.into_iter().filter(|&n| n != 1).collect();
    let second = warm_tenure(&records, &medium, (4, &[1]), &kept, plan);
    assert_eq!(
        (second.outcome, second.lost, second.report.installed),
        (MetadataOutcome::Open, Vec::new(), u64::from(before) - 1),
        "premise: the second tenure's load omits the covered entry and the tenure serves every checkpoint key its \
         coverage does not hold"
    );
    if second.published {
        kept.extend(plan.fill.map(|(new, _)| new));
    }
    let third = warm_tenure(&records, &medium, (5, &[1]), &kept, Warm::default());
    (cap, kept, third)
}

/// The history of a misread suffix: a first tenure that publishes a checkpoint of `before` fills, opens its suffix,
/// invalidates the key of `removed` and fills one more key, one record in each block of its suffix; a second tenure
/// whose load misreads each of those blocks and which runs `plan`; and a third tenure whose load meets no fault. Returns the keys judged, which are the keys the first tenure's checkpoint holds and did not remove and
/// the key the second tenure's fill published, and the third tenure. The key of the first tenure's last fill is not
/// judged: a faulted read was of its record.
fn misread_successor(before: u8, removed: Option<u8>, plan: Warm) -> (Vec<u8>, Tenure) {
    let (records, medium, kept) = first_tenure(
        before,
        First {
            removed,
            after: 1,
            ..First::default()
        },
    );
    assert!(
        kept.contains(&(before + 1)),
        "premise: the first tenure's fill through its suffix is acknowledged"
    );
    let mut judged: Vec<u8> = kept.into_iter().filter(|&n| n <= before).collect();
    let plan = Warm {
        misread: 1 + u32::from(removed.is_some()),
        ..plan
    };
    let second = warm_tenure(&records, &medium, (4, &[]), &judged, plan);
    assert_eq!(
        (second.outcome, second.lost, second.report.installed),
        (MetadataOutcome::Open, Vec::new(), u64::from(before)),
        "premise: the second tenure's load misses the block, restores the checkpoint's entries and serves the \
         judged keys"
    );
    assert_eq!(
        second.removed,
        plan.remove.is_some(),
        "premise: the second tenure's invalidation removes its entry"
    );
    judged.retain(|&n| plan.remove != Some(n));
    if second.published {
        judged.extend(plan.fill.map(|(new, _)| new));
    }
    let third = warm_tenure(&records, &medium, (5, &[]), &judged, Warm::default());
    (judged, third)
}

/// A fill of a key no tenure of a history holds, beside a held fill of another such key.
const NEW: Option<(u8, u8)> = Some((50, 51));

/// A first tenure at the entry cap attempts one more fill through its open suffix: every fill it acknowledged is
/// served after host loss, because an acknowledged member the next warm load cannot admit loses every object of the
/// record.
#[test]
fn every_fill_acknowledged_past_the_entry_cap_is_served_after_host_loss() {
    let cap = layout().entries as u8;
    let (records, medium, kept) = first_tenure(
        cap,
        First {
            after: 1,
            ..First::default()
        },
    );
    assert!(
        kept.len() >= usize::from(cap),
        "premise: the fills before the checkpoint were acknowledged"
    );
    let Tenure { outcome, lost, .. } =
        warm_tenure(&records, &medium, (4, &[]), &kept, Warm::default());
    assert!(
        outcome == MetadataOutcome::Open && lost.is_empty(),
        "a retained entry outside every damage set was lost on host loss: the first tenure acknowledged the fills \
         of {} keys under an entry cap of {cap}, removed none and published a checkpoint; the successor's warm \
         load ended {outcome:?} on undamaged media and keys {lost:?} do not serve their bytes",
        kept.len()
    );
}

/// A checkpoint of exactly the entry cap's fills, with none after it, loads warm and serves every key: the cap
/// itself is admitted.
#[test]
fn a_checkpoint_at_the_entry_cap_is_served_after_host_loss() {
    let cap = layout().entries as u8;
    let (records, medium, kept) = first_tenure(cap, First::default());
    assert_eq!(kept.len(), usize::from(cap), "premise: {cap} fills");
    let tenure = warm_tenure(&records, &medium, (4, &[]), &kept, Warm::default());
    assert_eq!(
        (tenure.outcome, tenure.lost),
        (MetadataOutcome::Open, Vec::new())
    );
}

/// A fill through the suffix that brings the membership to the entry cap is acknowledged and served after host
/// loss: the suffix refuses nothing at or below the cap.
#[test]
fn a_suffix_fill_that_reaches_the_entry_cap_is_served_after_host_loss() {
    let cap = layout().entries as u8;
    let (records, medium, kept) = first_tenure(
        cap - 1,
        First {
            after: 1,
            ..First::default()
        },
    );
    assert_eq!(kept.len(), usize::from(cap), "premise: {cap} fills");
    let tenure = warm_tenure(&records, &medium, (4, &[]), &kept, Warm::default());
    assert_eq!(
        (tenure.outcome, tenure.lost),
        (MetadataOutcome::Open, Vec::new())
    );
}

/// A fill acknowledged while a cold tenure's first capture pass is in flight is served after host loss. The fill's
/// insertion is unrecorded, since the tenure's suffix is neither required nor open, and its step lies above the
/// pass's `t0`: the pass is released, and the replacement pass that publishes holds the fill.
#[test]
fn every_fill_acknowledged_during_the_first_capture_pass_is_served_after_host_loss() {
    let (records, medium, kept) = first_tenure(
        1,
        First {
            unrecorded: 1,
            ..First::default()
        },
    );
    assert_eq!(kept, [1, 2], "premise: both fills are acknowledged");
    let Tenure { outcome, lost, .. } =
        warm_tenure(&records, &medium, (4, &[]), &kept, Warm::default());
    assert!(
        outcome == MetadataOutcome::Open && lost.is_empty(),
        "a retained entry outside every damage set was lost on host loss: the first tenure acknowledged the fill of \
         key 1, started its first capture pass, acknowledged the fill of key 2 while the pass was in flight and \
         published; the successor's warm load ended {outcome:?} on undamaged media and keys {lost:?} do not serve \
         their bytes"
    );
}

/// A cold first tenure at the entry cap starts its first capture pass and acknowledges one more fill while the pass
/// is in flight. The unrecorded insertion releases the pass, and a replacement pass refuses `TooManyEntries` while
/// the membership lies past the cap: no pass publishes a checkpoint that omits the fill.
#[test]
fn a_fill_past_the_entry_cap_during_the_first_pass_leaves_no_pass_that_omits_it() {
    let cap = layout().entries as u8;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let medium = media(MEDIA);
    let authority = ServingAuthority::fixture_under(session_at(3, 3));
    let (mut volume, control) =
        attach_under(&storage, &buffers, &medium, authority).expect("premise: the cold attach");
    bootstrap(&mut volume, &control);
    let mut dev = Device { volume, control };
    for n in 1..=cap {
        assert!(
            acknowledged(&storage, &mut dev, n),
            "premise: the fill of key {n} before the pass is acknowledged"
        );
    }
    let counter = start_pass(&storage);
    let past = acknowledged(&storage, &mut dev, cap + 1);
    let released = storage.submit_capture_unit(counter, || ());
    let ended = finish(&storage, counter);
    let again = storage.start_capture(usize::from(cap), true, 1024);
    assert_eq!(
        (past, released, ended, again),
        (
            true,
            Err(CaptureError::Released),
            Ok(()),
            Err(CaptureError::TooManyEntries)
        ),
        "the fill of key {} during the first pass releases it and no replacement pass starts past the cap",
        cap + 1
    );
}

/// Once a fill during the first pass released it, the replacement pass holds the suffix required: a fill and an
/// invalidation attempted while it is in flight each refuse `History` before their acknowledgment, the invalidated
/// entry stays, the pass publishes, and once the suffix opens the next fill is acknowledged through it. The
/// successor serves every acknowledged key.
#[test]
fn a_replacement_pass_refuses_fills_until_the_suffix_opens_and_publishes() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let medium = media(MEDIA);
    let session = session_at(3, 3).get();
    let authority = ServingAuthority::fixture_under(session_at(3, 3));
    let (mut volume, control) =
        attach_under(&storage, &buffers, &medium, authority).expect("premise: the cold attach");
    bootstrap(&mut volume, &control);
    let mut dev = Device { volume, control };
    let records = fresh_records();
    let mut host = client(&records);
    let read = host
        .read::<ShardRecord>(StoreKey::Shard(shard()))
        .expect("premise: the shard record reads");
    let own = Own::of(read.value());
    let mut possible = PossiblyNamed::new((shard(), session), layout(), None);
    assert!(
        acknowledged(&storage, &mut dev, 1),
        "premise: the fill of key 1 is acknowledged"
    );
    let first = start_pass(&storage);
    assert!(
        acknowledged(&storage, &mut dev, 2),
        "premise: the fill of key 2 during the first pass is acknowledged"
    );
    let counter = replaced(&storage, first);
    let during = attempted(&storage, &mut dev, 3);
    let removal = storage
        .invalidate(&key(1), 4, &mut WorkBudget::new(1 << 20))
        .map(|done| done.removed.is_some());
    let mut reader = storage.register().expect("premise: a reader registers");
    let kept = lookup(&mut reader, &key(1), 4).is_ok();
    drop(reader);
    assert_eq!(
        (removal, kept),
        (Err(InvalidateError::History), true),
        "the replacement pass refuses the invalidation of key 1 before its acknowledgment and keeps its entry"
    );
    let committed = publish_pass(
        &storage,
        &mut dev,
        (&mut host, &mut possible),
        (&read, own, None),
        (session, counter),
    );
    let (_, opened) = open_suffix(
        &mut host,
        &mut possible,
        (committed, own),
        (&storage, &[]),
        BOUNDS,
    )
    .expect("premise: the tenure's suffix is recorded");
    let after = attempted(&storage, &mut dev, 4);
    landed(&storage, &mut dev);
    drop(dev);
    assert_eq!(
        (counter != first, during, opened, after),
        (true, Err(FillPublishError::History), true, Ok(())),
        "the replacement pass refuses the fill of key 3 before its acknowledgment, publishes, and the suffix opens \
         and acknowledges key 4"
    );
    let tenure = warm_tenure(&records, &medium, (4, &[]), &[1, 2, 4], Warm::default());
    assert_eq!(
        (tenure.outcome, tenure.lost),
        (MetadataOutcome::Open, Vec::new())
    );
}

/// Replacing the key filled during the first pass keeps the recorded set at the entry cap: the suffix acknowledges
/// it and the successor serves that key with every checkpoint key.
#[test]
fn a_replacement_of_a_first_pass_fill_at_the_entry_cap_is_served_after_host_loss() {
    let cap = layout().entries as u8;
    let (records, medium, kept) = first_tenure(
        cap - 1,
        First {
            unrecorded: 1,
            after: 1,
            ..First::default()
        },
    );
    assert_eq!(
        kept.len(),
        usize::from(cap),
        "premise: the replacement through the suffix is acknowledged"
    );
    let tenure = warm_tenure(&records, &medium, (4, &[]), &kept, Warm::default());
    assert_eq!(
        (tenure.outcome, tenure.lost),
        (MetadataOutcome::Open, Vec::new())
    );
}

/// Two fills during the first pass bring the membership to the entry cap, and the replacement pass checkpoints
/// them, so a record of a second pass rebuilds every member at its cut beside each insert recorded after it. A fill
/// of a new key while that second pass is in flight would be that record's entry past the cap: every fill
/// acknowledged is served after host loss.
#[test]
fn every_fill_acknowledged_during_a_second_pass_at_the_entry_cap_is_served_after_host_loss() {
    let cap = layout().entries as u8;
    let (records, medium, kept) = first_tenure(
        cap - 2,
        First {
            unrecorded: 2,
            second: 1,
            ..First::default()
        },
    );
    assert!(
        kept.len() >= usize::from(cap),
        "premise: the replacement pass checkpoints the fills during the first pass"
    );
    let Tenure { outcome, lost, .. } =
        warm_tenure(&records, &medium, (4, &[]), &kept, Warm::default());
    assert!(
        outcome == MetadataOutcome::Open && lost.is_empty(),
        "a retained entry outside every damage set was lost on host loss: under an entry cap of {cap} the first \
         tenure acknowledged two fills while its first capture pass was in flight, opened its suffix at a \
         membership of {cap}, attempted one more fill while a second pass was in flight and published that pass; \
         its records hold {} keys, the successor's warm load ended {outcome:?} on undamaged media and keys \
         {lost:?} do not serve their bytes",
        kept.len()
    );
}

/// A fill during the second pass that brings the membership to the entry cap is acknowledged, and the successor
/// serves it with every key the second checkpoint holds.
#[test]
fn a_fill_during_a_second_pass_that_reaches_the_entry_cap_is_served_after_host_loss() {
    let cap = layout().entries as u8;
    let (records, medium, kept) = first_tenure(
        cap - 3,
        First {
            unrecorded: 2,
            second: 1,
            ..First::default()
        },
    );
    assert_eq!(
        kept.len(),
        usize::from(cap),
        "premise: the fill during the second pass is acknowledged"
    );
    let tenure = warm_tenure(&records, &medium, (4, &[]), &kept, Warm::default());
    assert_eq!(
        (tenure.outcome, tenure.lost),
        (MetadataOutcome::Open, Vec::new())
    );
}

/// A successor whose load omitted a covered entry of a checkpoint at the entry cap attempts a fill of a new key:
/// every fill acknowledged is served by the third tenure, because the stored record still rebuilds the omitted
/// entry beside any insert the successor records.
#[test]
fn every_fill_a_successor_acknowledges_beside_an_omitted_entry_is_served_after_host_loss() {
    let plan = Warm {
        fill: NEW,
        ..Warm::default()
    };
    let (cap, kept, Tenure { outcome, lost, .. }) = covered_successor(layout().entries as u8, plan);
    assert!(
        outcome == MetadataOutcome::Open && lost.is_empty(),
        "a retained entry outside every damage set was lost on host loss: the first tenure published a checkpoint \
         of {cap} fills under an entry cap of {cap}, the second tenure omitted one covered entry, acknowledged the \
         fills of {} keys in all and removed none; the third tenure's warm load ended {outcome:?} on undamaged media \
         and keys {lost:?} do not serve their bytes",
        kept.len()
    );
}

/// A successor that omits a covered entry and publishes nothing leaves a record the third tenure loads warm, with
/// every uncovered key served.
#[test]
fn a_successor_that_omits_an_entry_and_fills_nothing_is_served_after_host_loss() {
    let (cap, kept, third) = covered_successor(layout().entries as u8, Warm::default());
    assert_eq!(kept.len(), usize::from(cap) - 1, "premise: one key covered");
    assert_eq!(
        (third.outcome, third.lost),
        (MetadataOutcome::Open, Vec::new())
    );
}

/// A successor that published a checkpoint of its own members and ran one store step of its suffix fills to the
/// entry cap: the fill is acknowledged and served after host loss, because the record then names that tenure's
/// checkpoint and suffix alone.
#[test]
fn a_successor_fill_after_its_own_checkpoint_is_served_after_host_loss() {
    let plan = Warm {
        checkpoint: true,
        fill: NEW,
        ..Warm::default()
    };
    let (cap, kept, third) = covered_successor(layout().entries as u8, plan);
    assert_eq!(
        kept.len(),
        usize::from(cap),
        "premise: the successor's fill after its own checkpoint is acknowledged"
    );
    assert_eq!(
        (third.outcome, third.lost),
        (MetadataOutcome::Open, Vec::new())
    );
}

/// After a store step on a foreign read, the stored record still names the first tenure's checkpoint, which
/// contains the entry the successor's load omitted.
#[test]
fn every_fill_a_successor_acknowledges_after_a_store_step_on_a_foreign_read_is_served_after_host_loss()
 {
    let plan = Warm {
        foreign_step: true,
        fill: NEW,
        ..Warm::default()
    };
    let (cap, kept, Tenure { outcome, lost, .. }) = covered_successor(layout().entries as u8, plan);
    assert!(
        outcome == MetadataOutcome::Open && lost.is_empty(),
        "a retained entry outside every damage set was lost on host loss: the first tenure published a checkpoint \
         of {cap} fills under an entry cap of {cap}, the second tenure omitted one covered entry, ran a store step \
         of its suffix over a read of another tenure, acknowledged the fills of {} keys in all and removed none; \
         the third tenure's warm load ended {outcome:?} on undamaged media and keys {lost:?} do not serve their \
         bytes",
        kept.len()
    );
}

/// A successor whose load misread the predecessor's one suffix block, and so restored one entry fewer than the
/// record holds, attempts a fill of a new key: every judged key is served by the third tenure, whose fault-free
/// load reads the block the successor missed.
#[test]
fn every_fill_a_successor_acknowledges_behind_a_misread_suffix_block_is_served_after_host_loss() {
    let cap = layout().entries as u8;
    let plan = Warm {
        fill: NEW,
        ..Warm::default()
    };
    let (judged, Tenure { outcome, lost, .. }) = misread_successor(cap - 1, None, plan);
    assert!(
        outcome == MetadataOutcome::Open && lost.is_empty(),
        "a retained entry outside every damage set was lost on host loss: under an entry cap of {cap} the second \
         tenure's load misread the one suffix block of its predecessor and reported no damage; of the {} keys that \
         block does not hold, which a tenure acknowledged and none removed, the third tenure's warm load, with no \
         fault, ended {outcome:?} and keys {lost:?} do not serve their bytes",
        judged.len()
    );
}

/// A successor whose load misread the predecessor's suffix block and which publishes nothing leaves a record the
/// third tenure loads warm, with every judged key served.
#[test]
fn a_successor_that_misreads_a_suffix_block_and_fills_nothing_is_served_after_host_loss() {
    let cap = layout().entries as u8;
    let (judged, third) = misread_successor(cap - 1, None, Warm::default());
    assert_eq!(
        judged.len(),
        usize::from(cap) - 1,
        "premise: {cap} keys less one"
    );
    assert_eq!(
        (third.outcome, third.lost),
        (MetadataOutcome::Open, Vec::new())
    );
}

/// A successor whose load misread a removal and an insert of the predecessor's suffix removes the same key and
/// attempts a fill at the count it restored: every judged key is served by the third tenure, whose fault-free load
/// replays both misread blocks.
#[test]
fn every_fill_a_successor_acknowledges_behind_a_misread_removal_is_served_after_host_loss() {
    let cap = layout().entries as u8;
    let plan = Warm {
        remove: Some(1),
        fill: NEW,
        ..Warm::default()
    };
    let (judged, Tenure { outcome, lost, .. }) = misread_successor(cap, Some(1), plan);
    assert!(
        outcome == MetadataOutcome::Open && lost.is_empty(),
        "a retained entry outside every damage set was lost on host loss: under an entry cap of {cap} the second \
         tenure's load misread the two suffix blocks of its predecessor, which hold a removal and an insert, and \
         reported no damage; the tenure removed the key those blocks remove and filled at the count it restored; \
         of the {} keys those blocks do not hold, which a tenure acknowledged and none removed, the third \
         tenure's warm load, with no fault, ended {outcome:?} and keys {lost:?} do not serve their bytes",
        judged.len()
    );
}

/// Under a layout whose entry cap covers every slot of the pool, a successor's fill before any checkpoint of its
/// own is acknowledged and served after host loss: the entry-cap refusal applies only below the slot count.
#[test]
fn a_successor_fill_under_an_entry_cap_that_covers_the_slots_is_served_after_host_loss() {
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let (records, medium, mut kept) = first_tenure(UNIT_ENTRIES as u8, First::default());
    assert_eq!(kept.len(), UNIT_ENTRIES as usize, "premise: 41 fills");
    let plan = Warm {
        fill: NEW,
        ..Warm::default()
    };
    let second = warm_tenure(&records, &medium, (4, &[]), &kept, plan);
    assert_eq!(
        (second.outcome, second.lost, second.published),
        (MetadataOutcome::Open, Vec::new(), true),
        "premise: under an entry cap of 82 over 64 slots the successor's fill is acknowledged before any \
         checkpoint of its own"
    );
    kept.extend(NEW.map(|(new, _)| new));
    let third = warm_tenure(&records, &medium, (5, &[]), &kept, Warm::default());
    assert_eq!(
        (third.outcome, third.lost),
        (MetadataOutcome::Open, Vec::new())
    );
}

/// The keys of a history over pools of 64 and `narrow` slots, `narrow` below 64 and a multiple of the window plus
/// one: `narrow - 1` checkpoint keys, four for each window below `narrow - 1`, in window order, so each takes a slot
/// of its own window in a pool of 64; a key whose window lies past `narrow`; and two more keys of no tenure.
struct Keys {
    checkpoint: Vec<u8>,
    tail: u8,
    held: u8,
    new: u8,
}

fn keys(narrow: usize) -> Keys {
    let storage = storage(1);
    let window = crate::storage::free::WINDOW;
    let mut checkpoint = Vec::new();
    for start in (0..narrow - 1).step_by(window) {
        checkpoint.extend(
            (1..=u8::MAX)
                .filter(|&n| n != WIDE_KEY && placed(&storage, n).1 == start)
                .take(window),
        );
    }
    let mut unused = (1..=u8::MAX).filter(|n| *n != WIDE_KEY && !checkpoint.contains(n));
    let tail = unused
        .clone()
        .find(|&n| placed(&storage, n).1 >= narrow)
        .expect("premise: a key routes past the narrow pool");
    let mut others = unused.by_ref().filter(|&n| n != tail);
    let (held, new) = (others.next(), others.next());
    Keys {
        checkpoint,
        tail,
        held: held.expect("premise: a held key"),
        new: new.expect("premise: a new key"),
    }
}

/// The keys of `keys` that each of the storage's two index shards holds.
fn routed(storage: &Storage<TestPlatform>, keys: &[u8]) -> [usize; 2] {
    let mut shards = [0; 2];
    for &n in keys {
        shards[placed(storage, n).0] += 1;
    }
    shards
}

/// A first tenure over a pool of 64 slots: it fills the checkpoint keys of `keys`, publishes a checkpoint of them
/// and opens its suffix, then acknowledges through the suffix the fill of the tail key while a fill of the held key
/// is reserved and never published, so the tail takes a slot of its window and the unit above the lowest free one.
/// With `tail` [`Tail::Checkpoint`] the tenure fills the tail key before the checkpoint instead, so the checkpoint
/// holds it. Returns the store's records, the media and the tail's slot.
fn wide_first_tenure(keys: &Keys, tail: Tail) -> (Shared, Media, usize) {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let medium = media(MEDIA);
    let session = session_at(3, 3).get();
    let authority = ServingAuthority::fixture_under(session_at(3, 3));
    let (mut volume, control) =
        attach_under(&storage, &buffers, &medium, authority).expect("premise: the cold attach");
    bootstrap(&mut volume, &control);
    let mut dev = Device { volume, control };
    let records = fresh_records();
    let mut host = client(&records);
    let read = host
        .read::<ShardRecord>(StoreKey::Shard(shard()))
        .expect("premise: the shard record reads");
    let own = Own::of(read.value());
    let mut possible = PossiblyNamed::new((shard(), session), layout(), None);
    for &n in &keys.checkpoint {
        assert!(
            acknowledged(&storage, &mut dev, n),
            "premise: the fill of key {n} before the checkpoint is acknowledged"
        );
    }
    let mut slot = None;
    if tail == Tail::Checkpoint {
        let lease = fill(&storage, &mut dev, &key(keys.tail), &body(keys.tail))
            .expect("premise: the fill of the tail key before the checkpoint is acknowledged");
        slot = Some(lease.id().slot_index());
    }
    let counter = start_pass(&storage);
    let committed = publish_pass(
        &storage,
        &mut dev,
        (&mut host, &mut possible),
        (&read, own, None),
        (session, counter),
    );
    let (_, opened) = open_suffix(
        &mut host,
        &mut possible,
        (committed, own),
        (&storage, &[]),
        BOUNDS,
    )
    .expect("premise: the tenure's suffix is recorded");
    assert!(opened, "premise: the tenure's suffix log opens");
    if tail == Tail::Suffix {
        let held = reserved(&storage, &key(keys.held), &body(keys.held))
            .expect("premise: the held fill reserves");
        let lease = fill(&storage, &mut dev, &key(keys.tail), &body(keys.tail))
            .expect("premise: the fill through the suffix is acknowledged");
        slot = Some(lease.id().slot_index());
        drop((lease, held));
    }
    for shard in 0..2 {
        storage
            .service_fills(
                crate::index::ShardIndex(shard),
                8,
                &mut WorkBudget::new(1 << 20),
            )
            .expect("premise: the fill tables are serviced");
    }
    landed(&storage, &mut dev);
    drop(dev);
    (
        records,
        medium,
        slot.expect("premise: the tail key was filled"),
    )
}

/// Where a first tenure of 64 slots records its tail key.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tail {
    /// In its checkpoint.
    Checkpoint,
    /// Through its open suffix, after the checkpoint.
    Suffix,
}

/// How a history over pools of differing slot counts ended: the tail key and its slot in the first tenure, the new
/// key and whether the second tenure acknowledged its fill, the keys judged and the third tenure.
struct Narrowed {
    keys: Keys,
    slot: usize,
    published: bool,
    judged: Vec<u8>,
    third: Tenure,
}

/// Tenures of one volume over pools of 64, `narrow` and 64 slots under an entry cap of `narrow`. The first tenure
/// publishes a checkpoint of `narrow - 1` members in slots below `narrow - 1`, opens its suffix and acknowledges the
/// fill of the tail key, which takes a slot at or past `narrow`. The second tenure misreads the suffix block that
/// holds that fill, so its load restores `narrow - 1` entries and reports no damage, and it attempts the fill of the
/// new key into its one free slot. That fill shares neither the slot nor the unit of the misread one, so a replay
/// of the record keeps both once the second tenure acknowledges it. The third tenure's load meets no fault.
fn narrowed_successor(narrow: usize) -> Narrowed {
    let keys = keys(narrow);
    let (records, medium, slot) = wide_first_tenure(&keys, Tail::Suffix);
    assert!(
        slot >= narrow,
        "premise: the tail key takes slot {slot}, past the narrow pool"
    );
    let mut judged = keys.checkpoint.clone();
    let mut held = judged.clone();
    held.push(keys.new);
    let plan = Warm {
        slots: Some((narrow, routed(&storage(1), &held))),
        misread: 1,
        alone: Some(keys.new),
        ..Warm::default()
    };
    let second = warm_tenure(&records, &medium, (4, &[]), &judged, plan);
    assert_eq!(
        (second.outcome, second.lost, second.report.installed),
        (MetadataOutcome::Open, Vec::new(), narrow as u64 - 1),
        "premise: the second tenure's load misses the block, restores the checkpoint's entries and serves them"
    );
    if second.published {
        judged.push(keys.new);
    }
    let third = warm_tenure(&records, &medium, (5, &[]), &judged, Warm::default());
    Narrowed {
        keys,
        slot,
        published: second.published,
        judged,
        third,
    }
}

/// Tenures of 64, 41 and 64 slots under an entry cap of 41, where the second tenure misread the first tenure's
/// suffix block: every judged key should be served by the third tenure.
///
/// Known defect, pinned: pools of different slot counts on one volume. An inheriting tenure bounds the set a replay
/// rebuilds by its own slot count, 41 here, so the second tenure acknowledges its fill and the third tenure's load
/// refuses `Entries`. The test expects its own assertion, the retention property's, to fail on this history, which
/// breaks ONE-SLOT-COUNT of `storage::recovery::suffix`.
#[test]
#[should_panic(expected = "a retained entry outside every damage set was lost on host loss")]
fn every_fill_a_successor_of_fewer_slots_acknowledges_behind_a_misread_suffix_block_is_served_after_host_loss()
 {
    let cap = layout().entries as usize;
    let Narrowed {
        keys,
        slot,
        published,
        judged,
        third: Tenure { outcome, lost, .. },
    } = narrowed_successor(cap);
    assert!(
        outcome == MetadataOutcome::Open && lost.is_empty(),
        "a retained entry outside every damage set was lost on host loss: under an entry cap of {cap} the first \
         tenure of 64 slots recorded key {} in slot {slot}, the second tenure of {cap} slots misread that block \
         and reported no damage, and its fill of key {} was {}; of the {} judged keys the third tenure of 64 \
         slots, with no fault, ended {outcome:?} and keys {lost:?} do not serve their bytes",
        keys.tail,
        keys.new,
        if published { "acknowledged" } else { "refused" },
        judged.len()
    );
}

/// The control of the history over pools of 64, 41 and 64 slots, which pins the defect's path (pools of different
/// slot counts on one volume): the second tenure's bound is its slot count of 41, so it acknowledges its fill at a
/// membership of 41, and the third tenure's load counts 42 entries and refuses `Entries`.
#[test]
fn a_successor_bounded_by_its_own_slot_count_acknowledges_a_fill_the_next_load_refuses() {
    let narrowed = narrowed_successor(layout().entries as usize);
    assert!(
        narrowed.published,
        "the slot-count bound acknowledges the fill"
    );
    assert_eq!(
        narrowed.third.outcome,
        MetadataOutcome::Unloadable(crate::storage::recovery::LoadRefusal::Entries)
    );
}

/// A body one byte past one extent's payload, which a storage with a sequence arena admits as an object of two
/// extents.
fn two_extents(n: u8) -> Vec<u8> {
    vec![n; crate::storage::EXTENT_PAYLOAD as usize + 1]
}

/// What a tenure over a storage with a sequence arena showed when it attempted a fill of two extents through its
/// open suffix: the fill's outcome, the membership's members and extent rows before and after it, the suffix
/// records before and after it, and, once the fill was acknowledged, how the stage of the next checkpoint of the
/// membership ended.
struct Rows {
    fill: Result<(), crate::storage::FillPublishError>,
    members: (usize, usize),
    rows: (u64, u64),
    records: (u64, u64),
    next: Option<Result<(), crate::storage::checkpoint::StageRefusal>>,
}

/// The membership's members, its extent rows and the suffix's next record sequence.
fn membership(storage: &Storage<TestPlatform>) -> (usize, u64, u64) {
    use std::sync::atomic::Ordering;
    let pool = storage.pool();
    let seq = storage
        .with_suffix(|log| log.next_seq())
        .expect("premise: the capture mutex");
    (
        pool.eligible.load(Ordering::Relaxed),
        pool.member_rows.load(Ordering::Relaxed),
        seq,
    )
}

/// A tenure over the sequence-arena storage, under the layout's entry cap of 3, outside any capturing tenure: it
/// fills key 1 with two extents, publishes a checkpoint of that member, two rows, opens its suffix and attempts the
/// fill of key 2 with two extents, which leaves two members of four rows. A fill it acknowledges is followed by a
/// capture pass whose stage over the membership is attempted.
fn two_extent_tenure() -> Rows {
    ENTRIES.with(|entries| entries.set(3));
    let storage = super::super::sim_tests::sequence_storage();
    let buffers = arena_with(4, 9);
    let medium = media(MEDIA);
    let session = session_at(3, 3).get();
    let authority = ServingAuthority::fixture_under(session_at(3, 3));
    let (mut volume, control) =
        attach_under(&storage, &buffers, &medium, authority).expect("premise: the cold attach");
    bootstrap(&mut volume, &control);
    let mut dev = Device { volume, control };
    let records = fresh_records();
    let mut host = client(&records);
    let read = host
        .read::<ShardRecord>(StoreKey::Shard(shard()))
        .expect("premise: the shard record reads");
    let own = Own::of(read.value());
    let mut possible = PossiblyNamed::new((shard(), session), layout(), None);
    fill(&storage, &mut dev, &key(1), &two_extents(1))
        .expect("premise: the fill of two extents is acknowledged");
    let counter = start_pass(&storage);
    let committed = publish_pass(
        &storage,
        &mut dev,
        (&mut host, &mut possible),
        (&read, own, None),
        (session, counter),
    );
    let (read, opened) = open_suffix(
        &mut host,
        &mut possible,
        (committed, own),
        (&storage, &[]),
        BOUNDS,
    )
    .expect("premise: the tenure's suffix is recorded");
    assert!(opened, "premise: the tenure's suffix log opens");
    let before = membership(&storage);
    assert_eq!(
        (before.0, before.1),
        (1, 2),
        "premise: one member of two rows"
    );
    assert_eq!(
        storage
            .pool()
            .member_units
            .load(std::sync::atomic::Ordering::Relaxed),
        2 * u64::from(crate::storage::held::DIRECT_UNITS),
        "the membership counts a member of two extents as the widest extent for each of them"
    );
    let fill = fill(&storage, &mut dev, &key(2), &two_extents(2)).map(drop);
    landed(&storage, &mut dev);
    let after = membership(&storage);
    let next = fill.is_ok().then(|| {
        let counter = start_pass(&storage);
        let entries = drain(&storage);
        let checkpoint = Checkpoint {
            shard: shard(),
            session,
            capture: counter,
        };
        let named = read.value().checkpoint;
        let mut possible = PossiblyNamed::new((shard(), session), layout(), named);
        StagedCheckpoint::new(
            (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
            &mut possible,
            (checkpoint, &entries),
            &EngineBudget::unlimited(),
        )
        .map(drop)
    });
    drop(dev);
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
    Rows {
        fill,
        members: (before.0, after.0),
        rows: (before.1, after.1),
        records: (before.2, after.2),
        next,
    }
}

/// On a storage with a sequence arena, outside a capturing tenure, the entry-cap guard counts extent rows, as a
/// checkpoint's placement does: a fill of two extents that would leave two members of four rows under an entry cap
/// of 3 is refused `History` before any change, so the membership, its rows and the suffix's records stay as they
/// were.
#[test]
fn a_fill_whose_extent_rows_pass_the_entry_cap_is_refused_before_any_change() {
    let Rows {
        fill,
        members,
        rows,
        records,
        next,
    } = two_extent_tenure();
    assert_eq!(fill, Err(crate::storage::FillPublishError::History));
    assert_eq!(members, (1, 1), "no member was added");
    assert_eq!(rows, (2, 2), "no row was added");
    assert_eq!(records.0, records.1, "no suffix record was appended");
    assert!(next.is_none());
}

/// The control of the guard's row count: with the member count planted as its bound, the fill of two extents is
/// acknowledged at two members, within the cap of 3, and the next checkpoint of the membership's four rows is
/// refused `Entries` at its placement.
#[test]
fn a_guard_that_counts_members_acknowledges_a_fill_whose_checkpoint_is_refused_for_its_rows() {
    use crate::storage::checkpoint::{ReserveRefusal, StageRefusal};
    use crate::storage::publication::MEMBER_COUNT;
    use crate::storage::volume::placement::PlacementRefusal;
    MEMBER_COUNT.with(|plant| plant.set(true));
    let rows = two_extent_tenure();
    MEMBER_COUNT.with(|plant| plant.set(false));
    assert_eq!(rows.fill, Ok(()));
    assert_eq!(rows.members, (1, 2));
    assert_eq!(rows.rows, (2, 4));
    assert_eq!(
        rows.next,
        Some(Err(StageRefusal::Reserve(ReserveRefusal::Placement(
            PlacementRefusal::Entries { entries: 4, cap: 3 }
        ))))
    );
}

/// The bystander of the placement history. It is filled first, so the entry's extent lies behind it and opens the
/// free run once it returns.
const BYSTANDER: u8 = 1;
/// The entry the placement history removes. Its REMOVE record never reaches the media.
const ENTRY: u8 = 2;
/// The key of the object of two extents that the placement history promises and never publishes.
const PROMISED: u8 = 3;

/// What one placement history showed, in plain values that the tests judge once both tenures are gone.
#[derive(Debug)]
struct Placement {
    /// The first unit and the unit count of the entry's extent.
    extent: (u64, u32),
    /// Step 4: the allocator's free units behind `Storage::close`, which step 3 asserts equal to those behind the
    /// slot service under open admission, and behind the slot service under the closed admission.
    free: [u64; 2],
    /// Step 4: whether the allocator's bitmap held every unit of the entry's extent free behind that service.
    returned: bool,
    /// The LSN of the block the entry's REMOVE record lies in, from the position word of the entry's slot in step 2.
    block: u64,
    /// Step 4: the durable prefix behind that service; every block of the tenure below it is durable.
    prefix: u64,
    /// The write commands the device had accepted: at the suffix's open, where the log holds no record and the
    /// helper's wait for the suffix's blocks therefore ticks nothing, at the close, behind step 4's slot service and
    /// at the crash.
    writes: [usize; 4],
    /// Step 5: the extents the builder's sequence listed, first unit and unit count each. The helper holds their
    /// units to the units that left the allocator's free set across the placement.
    placed: Vec<(u64, u32)>,
    /// Step 6: how the shard hold answered the placement, `Ok` for a grant, whose fill the history aborts.
    hold: Result<(), FillReserveError>,
    /// Step 8: the successor's tenure over the entry and the bystander: how its load ended, the entries it
    /// installed, the keys it does not serve with their published bytes, and those of them its lookup did not find.
    successor: Tenure,
}

/// The extents the sequence of slot `slot` lists, first unit and unit count each, read under one pool hold.
fn listed(storage: &Storage<TestPlatform>, slot: usize) -> Vec<(u64, u32)> {
    let pool = storage.live_pool().expect("premise: a live storage");
    let mut access = pool.lock().expect("premise: the pool gate");
    let mut tables = access.tables();
    let (block, count, owner) =
        (tables.sequence(slot)).expect("premise: the slot holds a sequence");
    let listed = (tables.blocks().prefix(block, owner, count))
        .expect("premise: the sequence's block answers its owner")
        .iter()
        .map(|&bits| crate::storage::ExtentLocator::from_bits(bits))
        .map(|extent| (extent.start_unit(), extent.len_units()))
        .collect();
    access.release();
    listed
}

/// The units of the allocator's free set, read under one pool hold.
fn free_set(storage: &Storage<TestPlatform>) -> std::collections::BTreeSet<u64> {
    (crate::storage::boundary_tests::free_runs(storage).into_iter())
        .flat_map(|(at, len)| at..at + len)
        .collect()
}

/// The placement history, on the storage with a sequence arena. Its property is the closed case of
/// EXCLUSION-BEFORE-REUSE of the `storage` module, for the one claim that the close does not refuse under the pool
/// gate: after a pool-gate holder observes the close, service returns held slots, and no write of the tenure
/// reaches a returned extent. A builder's placement reads the readiness word under the pool gate and no admission
/// cutoff, and `Storage::close` leaves that word, so behind the close a placement can still take units, those of a
/// returned extent included; the shard hold that would build its owner reads the cutoff.
///
/// 1. A cold tenure fills the bystander and then the entry, one extent each, publishes a checkpoint of both
///    through the store double and opens its suffix. Once the suffix's blocks landed the history calls nothing on
///    the volume but the reads of its readiness word and of its durable prefix word, so the tenure's device is
///    given no command from there to the crash.
/// 2. A fill of an object of two extents is promised. The entry is removed by `Storage::remove`, which tells no
///    client and adds no coverage, and slot service runs.
/// 3. `Storage::close`.
/// 4. Slot service runs under the closed admission.
/// 5. The builder places both extents.
/// 6. The placement asks for its shard hold.
/// 7. With `plant`, one unit that holds a valid record of the promised key is written over the entry's extent,
///    a unit the placement took, on the media, with no device command. The tenure crashes: its device is dropped
///    with no quiesce.
/// 8. A successor loads warm over the same media and store double, on the storage with a sequence arena, and
///    looks the entry and the bystander up.
///
/// The helper asserts the premises of steps 1 to 3, that step 5 places both extents and that the builder's sequence
/// lists the units the placement took, and the premises of the crash and of the successor's load, and returns the
/// values the judgments of steps 4 to 8 read.
fn placement_behind_a_close(plant: bool) -> Placement {
    use crate::storage::attempt_tests::begin;
    use crate::storage::owner_fixture::units_free;
    use crate::storage::publication_tests::{admit, drain as serve};
    use crate::storage::publish_tests::{TRIES, budget};
    use crate::storage::volume_fixture::{place, record_bytes, writes};
    use std::sync::atomic::Ordering;
    let storage = super::super::sim_tests::sequence_storage();
    let buffers = arena_with(4, 9);
    let mut dev = super::super::sim_tests::cold(&storage, &buffers);
    let medium = dev.control.shared_media();
    let session = dev.volume.tenure_session();
    let records = fresh_records();
    let mut host = client(&records);
    let read = host
        .read::<ShardRecord>(StoreKey::Shard(shard()))
        .expect("premise: the shard record reads");
    let own = Own::of(read.value());
    let mut possible = PossiblyNamed::new((shard(), session), layout(), None);

    // Step 1.
    for n in [BYSTANDER, ENTRY] {
        assert!(
            acknowledged(&storage, &mut dev, n),
            "premise: the fill of key {n} is acknowledged"
        );
    }
    let counter = start_pass(&storage);
    let committed = publish_pass(
        &storage,
        &mut dev,
        (&mut host, &mut possible),
        (&read, own, None),
        (session, counter),
    );
    let (read, opened) = open_suffix(
        &mut host,
        &mut possible,
        (committed, own),
        (&storage, &[]),
        BOUNDS,
    )
    .expect("premise: the tenure's suffix is recorded");
    assert!(opened, "premise: the tenure's suffix log opens");
    let at_open = writes(&dev.control);
    landed(&storage, &mut dev);
    let checkpoint = read.value().checkpoint;
    assert_eq!(
        (
            checkpoint.map(|named| (named.session, named.capture)),
            membership(&storage).0
        ),
        (Some((session, counter)), 2),
        "premise: the store's record names the checkpoint of the history's pass, and the membership holds the \
         entry and the bystander"
    );
    let entry = {
        let mut reader = storage.register().expect("premise: a reader registers");
        (lookup(&mut reader, &key(ENTRY), 4).expect("premise: the entry is served")).id()
    };
    let locator = storage.pool().records()[entry.slot_index()].locator();
    let extent = (locator.start_unit(), locator.len_units());
    let free_units = || units(&storage).0;
    let durable = |dev: &Device<'_, '_>| dev.volume.journal_words.prefix.load(Ordering::Acquire);
    // The suffix log's open block and its queue, read under the capture mutex: the blocks that wait for
    // durability, the open block counted once it holds a record, and the open block's bytes.
    let queue = || {
        let capture = (storage.pool().capture_lock()).expect("premise: the capture mutex");
        (capture.suffix.head(), capture.suffix.queued())
    };

    // Step 2. The promise takes the slot the claim cursor names.
    let two = two_extents(PROMISED);
    let admitted = admit(&storage, 4, two.len());
    let slot = storage.pool().claim_order(None, 1)[0];
    let mut placing = begin(&storage, &key(PROMISED))
        .expect("premise: the fill of the promised key begins")
        .promise_storage(admitted, Some(4), Some(two.len()), &mut budget())
        .expect("premise: the object of two extents is promised");
    let (head, idle) = queue();
    let removed = storage.remove(&key(ENTRY), entry, TRIES, &mut budget());
    let (open, queued) = queue();
    let position = slot_position(&storage, entry.slot_index());
    let tail = storage.pool().suffix_tail.load(Ordering::Relaxed);
    let block = position >> 32;
    assert_eq!(
        (idle, queued.0, queued.1 > 0, open, block),
        ((0, 0), 1, true, head, open),
        "premise: the suffix log holds no record ahead of the removal and one block with a record behind it, \
         its open block, the one open ahead of the removal, whose LSN the position word of the entry's slot \
         names: queued {queued:?}, the removal's result {removed:?}"
    );
    let before = free_units();
    serve(&storage);
    let waiting =
        (storage.service(&mut WorkBudget::new(1 << 10))).map(|pass| pass.awaiting_journal);
    let (prefix_served, free_served) = (durable(&dev), free_units());
    assert_eq!(
        (
            placing.placed(),
            listed(&storage, slot).len(),
            removed,
            position.checked_add(1),
            waiting,
            free_served
        ),
        (0, 0, Ok(RetireOutcome::Recorded), Some(tail), Ok(1), before),
        "premise: the promise placed nothing and its sequence lists no extent, the removal is recorded, the log's \
         tail is past the entry's REMOVE record, and slot service under open admission leaves one retired slot \
         with no right waiting for the journal and frees no unit"
    );
    assert!(
        prefix_served <= block,
        "premise: the durable prefix {prefix_served} is not past the block {block} of the entry's REMOVE record"
    );

    // Step 3. The close itself returns nothing: the units step 4 judges return under the slot service behind it.
    storage.close();
    let free_closed = free_units();
    assert_eq!(
        (
            storage.is_closed(),
            dev.volume.readiness(),
            free_closed,
            units_free(&storage, extent)
        ),
        (true, crate::storage::Readiness::Live, free_served, false),
        "premise: behind the close the storage reads closed, the readiness word reads Live, and the close freed \
         no unit and left the entry's extent held"
    );
    let at_close = writes(&dev.control);

    // Step 4.
    serve(&storage);
    let free = [free_closed, free_units()];
    let returned = units_free(&storage, extent);
    let prefix = durable(&dev);
    let at_return = writes(&dev.control);

    // Step 5. One call's budget funds both extents. The free set is read ahead of the placement and behind it,
    // and the units that left it are the units the placement took.
    let free_ahead = free_set(&storage);
    assert_eq!(
        placing.place(&mut budget()),
        Ok(true),
        "premise: behind the close the builder places both extents"
    );
    let placed = listed(&storage, slot);
    let taken: Vec<u64> = (free_ahead.difference(&free_set(&storage)).copied()).collect();
    let mut named: Vec<u64> = (placed.iter())
        .flat_map(|&(at, len)| at..at + u64::from(len))
        .collect();
    named.sort_unstable();
    assert_eq!(
        (placed.len(), named),
        (2, taken),
        "premise: behind the close the builder's sequence lists two extents, and the units they name are, each \
         once, the units the placement took from the allocator's free set: {placed:?}"
    );

    // Step 6. A granted fill is aborted, and the judge reports the grant.
    let hold = placing
        .reserve_storage(TRIES, &mut budget())
        .map(|fill| fill.abort());

    // Step 7. The plant is a valid one-extent record of the promised key under the entry's own allocation, so in
    // the header's identity the key alone differs from the entry's record.
    if plant {
        let promised = key(PROMISED);
        let record = record_bytes(
            &storage,
            promised,
            entry,
            session,
            &promised[..4],
            &body(PROMISED),
        );
        place(&storage, &dev.control, locator, &record);
    }
    let accepted = [at_open, at_close, at_return, writes(&dev.control)];
    drop(dev);
    let kept = client(&records)
        .read::<ShardRecord>(StoreKey::Shard(shard()))
        .expect("premise: the shard record reads at the crash");
    assert_eq!(
        kept.value().checkpoint,
        checkpoint,
        "premise: at the crash the store's record still names the checkpoint of the history's pass"
    );

    // Step 8.
    let plan = Warm {
        arena: true,
        ..Warm::default()
    };
    let successor = warm_tenure(&records, &medium, (4, &[]), &[ENTRY, BYSTANDER], plan);
    Placement {
        extent,
        free,
        returned,
        block,
        prefix,
        writes: accepted,
        placed,
        hold,
        successor,
    }
}

/// Judges one placement history in the order of its steps 4 to 8. Behind the suffix's landing the history calls
/// nothing on the volume but the reads of its readiness word and of its durable prefix word, which stage and
/// submit no command, so the device's count cannot move from there whatever the storage does: its two comparisons
/// pin that schedule and show that the REMOVE's block reached no device. The first comparison starts at the
/// suffix's open. The opened suffix holds no record, so the helper's wait for its blocks finds the log idle and
/// ticks nothing, and the volume gets no turn between the count's sample at the open and the wait's end.
/// Step 8 judges the bystander's bytes ahead of the entry's, and that the successor's lookup found the entry's key
/// ahead of the entry's bytes, so the control, which expects the message of the entry's bytes, passes only where
/// the bystander is served and the successor's index holds the entry.
fn judge_placement(seen: &Placement) {
    let (start, units) = seen.extent;
    let [free_before, free_after] = seen.free;
    let [at_open, at_close, at_return, at_crash] = seen.writes;
    assert_eq!(
        (
            free_after,
            seen.returned,
            seen.prefix <= seen.block,
            at_return
        ),
        (free_before + u64::from(units), true, true, at_open),
        "slot service under the closed admission frees the units of the entry's extent while the REMOVE's block \
         lies outside the durable prefix and the device has accepted no write since the suffix opened: {seen:?}"
    );
    assert!(
        (seen.placed.iter()).any(|&(at, len)| (at..at + u64::from(len)).contains(&start)),
        "one extent the placement took behind the close holds the first unit of the returned extent: {seen:?}"
    );
    assert_eq!(
        seen.hold,
        Err(FillReserveError::Closed),
        "the shard hold refuses the placement's owner Closed: {seen:?}"
    );
    assert_eq!(
        at_crash, at_close,
        "the device accepts no write command from the close to the crash: {seen:?}"
    );
    assert_eq!(
        (seen.successor.outcome, seen.successor.report.installed),
        (MetadataOutcome::Open, 2),
        "the successor's load ends open with the entry and the bystander installed: {seen:?}"
    );
    assert!(
        !seen.successor.lost.contains(&BYSTANDER),
        "the successor's load serves the bystander's exact published bytes: {seen:?}"
    );
    assert!(
        !seen.successor.missing.contains(&ENTRY),
        "the successor's lookup finds the removed entry's key: {seen:?}"
    );
    assert!(
        !seen.successor.lost.contains(&ENTRY),
        "the successor's load serves the removed entry's exact published bytes: {seen:?}"
    );
}

/// Behind `Storage::close` and a slot returned under the closed admission, a promised object's placement takes
/// units of the returned extent and its owner is refused `Closed` at the shard hold; the device accepts no write
/// command from the close to the crash, and the successor's load restores the entry, whose removal never became
/// durable, and serves it and the bystander their exact published bytes.
#[test]
fn a_placement_behind_a_close_takes_units_of_a_closed_return_and_no_write_of_the_tenure_reaches_them()
 {
    judge_placement(&placement_behind_a_close(false));
}

/// Planted defect: a valid record of the promised key lies on the entry's extent, a unit the refused owner's
/// placement took. Every premise holds, the judgments of steps 4 to 7, of the load, of the bystander's bytes and of
/// the lookup of the entry's key pass, and the successor does not serve the entry its published bytes, which fails
/// the judgment of the entry's bytes.
#[test]
#[should_panic(expected = "the successor's load serves the removed entry's exact published bytes")]
fn negative_control_a_record_of_the_promised_key_on_the_returned_extent_fails_the_successors_read()
{
    judge_placement(&placement_behind_a_close(true));
}

/// A writer of 64 slots under an entry cap of 82 records a key in a slot at or past 41, in its checkpoint or through
/// its suffix, with no fault; a successor of 41 slots loads the record.
fn narrower_reader(tail: Tail) -> (usize, Tenure) {
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let narrow = UNIT_ENTRIES as usize;
    let keys = keys(narrow);
    let (records, medium, slot) = wide_first_tenure(&keys, tail);
    assert!(
        slot >= narrow,
        "premise: the tail key takes slot {slot}, past the narrow pool"
    );
    let mut loaded = keys.checkpoint.clone();
    loaded.push(keys.tail);
    let plan = Warm {
        slots: Some((narrow, routed(&storage(1), &loaded))),
        damaged: u32::from(tail == Tail::Suffix),
        ..Warm::default()
    };
    (
        slot,
        warm_tenure(&records, &medium, (4, &[]), &loaded, plan),
    )
}

/// Known defect, pinned: pools of different slot counts on one volume. A successor of 41 slots refuses the history
/// of a writer of 64 slots under an entry cap of 82 that holds a key in a slot past 40, with no fault on the media.
/// A key in the checkpoint ends the load `Unloadable(Slot)`, the checkpoint guard's refusal of a slot at or past the
/// reader's slot count. A key recorded through the suffix makes its block a damage hole, which the load reports and
/// refuses as `Unloadable(StaleWrite)`. A smaller reader cannot load a larger writer's history.
#[test]
fn a_successor_of_fewer_slots_refuses_a_wider_writers_history() {
    use crate::storage::recovery::LoadRefusal;
    for (tail, refusal) in [
        (Tail::Checkpoint, LoadRefusal::Slot),
        (Tail::Suffix, LoadRefusal::StaleWrite),
    ] {
        let (slot, tenure) = narrower_reader(tail);
        assert_eq!(
            (tenure.outcome, tenure.report.installed),
            (MetadataOutcome::Unloadable(refusal), 0),
            "the tail key in slot {slot}"
        );
    }
}

/// What a pool holds claimed once its tenure is lost: its free units, the partition of its slots, the raw bytes a
/// fill holds reserved, the lease credits in use, the membership's unit counter, and the additional-key claims
/// its index's shards hold for places that are not yet published.
#[derive(Debug, PartialEq, Eq)]
struct Claims {
    free: u64,
    slots: crate::storage::SlotPartition,
    reserved: usize,
    credits: usize,
    counted: u64,
    index: usize,
}

/// The claims `storage`'s pool holds once its service ran, as a tenure's owner runs it: a refused fill parks its
/// slot and its units for that service. It judges the membership's unit counter against the units the pool's
/// resident slots hold, each of one extent here: a slot that joined or left the membership by another count than
/// its units fails here.
fn claims(storage: &Storage<TestPlatform>) -> Claims {
    use std::sync::atomic::Ordering;
    crate::storage::publication_tests::drain(storage);
    let ledger = (storage.pool_report().and_then(|report| report.ledger))
        .expect("premise: a live pool's ledger");
    let credits = (storage.lease_report()).expect("premise: a live storage");
    let mut facts = Vec::new();
    (storage.slot_facts_into(&mut facts)).expect("premise: a live pool");
    let held = facts.iter().filter(|fact| fact.resident);
    let held: u64 = held.map(|fact| u64::from(fact.len_units)).sum();
    let counted = storage.pool().member_units.load(Ordering::Relaxed);
    assert_eq!(
        counted, held,
        "the membership's unit counter is the sum of its members' units"
    );
    let index = (0..2)
        .map(|shard| {
            (storage.shard_report(crate::index::ShardIndex(shard)))
                .expect("premise: each of the fixture's two index shards reports")
                .reserved
        })
        .sum();
    Claims {
        free: units(storage).0,
        slots: ledger.slots,
        reserved: ledger.raw.reserved,
        credits: credits.reserved,
        counted,
        index,
    }
}

/// The claims of a pool of the unit capacity whose every claim is a member's: `members` resident slots that hold
/// `units` units between them, of 64 slots and 65 payload units, nothing a fill holds in the pool, and no
/// additional-key claim of a fill in the index.
fn members_alone(members: usize, units: u64) -> Claims {
    Claims {
        free: 65 - units,
        slots: crate::storage::SlotPartition {
            free: 64 - members,
            resident: members,
            ..Default::default()
        },
        reserved: 0,
        credits: 0,
        counted: units,
        index: 0,
    }
}

/// What a history of the unit capacity showed: where the first tenure's stored record places the key whose entry
/// the second tenure's load left out; the second tenure, the records its suffix holds, where its pool holds the
/// key of the fill it attempted alone and where the stored record it left places that key (`None` where it
/// acknowledged a refill of a key the first tenure filled, which the record then names twice), and the claims its
/// pool holds; the third tenure, the keys it was judged by and, where its load ended `Open`, the claims its pool
/// holds; and the store's records and the media they ran over.
struct Capacity {
    absent: Located,
    second: Tenure,
    recorded: u64,
    placed: Option<Located>,
    claims: Claims,
    written: Option<Located>,
    third: Tenure,
    judged: Vec<u8>,
    last: Option<Claims>,
    records: Shared,
    medium: Media,
}

/// The plan of a warm tenure whose one step is the attempt of the wide fill.
fn wide() -> Warm {
    Warm {
        alone: Some(WIDE_KEY),
        ..Warm::default()
    }
}

/// A history of the unit capacity, three tenures over [`capacity_storage`] under an entry cap of 82, which covers
/// the pool's 64 slots, so no bound on entries refuses a fill. The first tenure publishes a checkpoint of `before`
/// fills of one unit each and runs `first`. The second loads under a coverage that holds `covered` and runs the
/// first of the two plans; the third loads the same record under the same coverage and runs the second.
/// `absent` is the key whose entry the second tenure's load leaves out, which the first tenure's stored record
/// places in the units of its record: a row of its checkpoint, or, where the second tenure's load misreads, the one
/// insert of the first block of its suffix, the block at the suffix's certified end, in the device unit the fault
/// takes. The second tenure's load ends `Open`, installs an entry for every other key the first tenure
/// acknowledged, and the tenure serves each of them. The third tenure is judged by those keys less the ones the
/// second removed, and by the key of the fill the second attempted alone where the second acknowledged it. The
/// store's coverage pages hold version 0 of each key of `covered` under the first tenure's fence, so a host that
/// restarts over the store fences the coverage the loads ran under.
fn capacity_history(
    (before, first): (u8, First),
    (covered, absent): (&[u8], u8),
    [second, third]: [Warm; 2],
) -> Capacity {
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let storage = capacity_storage();
    let (records, medium, kept) = first_tenure_on(&storage, before, first);
    for &n in covered {
        super::super::sim_tests::acknowledged_invalidation(&records, key(n));
    }
    assert!(
        kept.contains(&absent),
        "premise: the first tenure acknowledged the fill of key {absent}"
    );
    let mut judged: Vec<u8> = kept.into_iter().filter(|&n| n != absent).collect();
    let units = match absent {
        WIDE_KEY => u64::from(WIDE),
        _ => 1,
    };
    if second.misread > 0 {
        use crate::storage::recovery::delta::Record;
        let record = restart_tests::shard_now(&records);
        let suffix =
            *(record.ancestry.as_slice().last()).expect("premise: the record names a suffix");
        let unit = first_block() as usize;
        let block = super::super::sim_tests::block_records_at(
            &medium.borrow(),
            unit,
            suffix.session,
            suffix.certified,
        );
        assert!(
            matches!(block.as_slice(), [Record::Insert(entry)] if entry.key == key(absent)),
            "premise: the device unit the second tenure's load misreads holds the block at the certified end of \
             the first tenure's suffix, whose one record is the insert of key {absent}: {block:?}"
        );
    }
    let absent = stored(&storage, (&records, &medium), absent).expect(
        "premise: the first tenure's stored record names the key the second tenure's load leaves out",
    );
    assert_eq!(
        absent.units.end - absent.units.start,
        units,
        "premise: the absent entry holds the units of its record"
    );
    let (storage, world) = (capacity_storage(), (&records, &medium));
    let ran = warm_tenure_on(&storage, world, (4, covered), &judged, second);
    assert_eq!(
        (ran.outcome, &ran.lost, ran.report.installed),
        (MetadataOutcome::Open, &Vec::new(), judged.len() as u64),
        "premise: the second tenure's load ends Open without the absent entry, and the tenure serves every other \
         key the first tenure acknowledged"
    );
    let recorded = membership(&storage).2;
    let placed = second.alone.and_then(|n| located(&storage, n));
    // `stored` reads a key the record names once, and a record names twice a key of the first tenure whose refill
    // the second acknowledged.
    let refilled = ran.published && second.alone.is_some_and(|n| judged.contains(&n));
    let wrote = second.alone.filter(|_| !refilled);
    let written = wrote.and_then(|n| stored(&storage, world, n));
    let held = claims(&storage);
    judged.retain(|&n| ![second.remove, second.evict].contains(&Some(n)));
    if ran.published {
        judged.extend(second.alone);
    }
    let storage = capacity_storage();
    let third = warm_tenure_on(&storage, world, (5, covered), &judged, third);
    let last = (third.outcome == MetadataOutcome::Open).then(|| claims(&storage));
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
    Capacity {
        absent,
        second: ran,
        recorded,
        placed,
        claims: held,
        written,
        third,
        judged,
        last,
        records,
        medium,
    }
}

/// A further tenure of a history of the unit capacity, of session `(3, e)`: it loads the history's record on a
/// fresh [`capacity_storage`] under a coverage that holds `covered`, is judged by the history's keys and runs
/// `plan`.
fn further_tenure(seen: &Capacity, (e, covered): (u32, &[u8]), plan: Warm) -> Tenure {
    further_tenure_on(&capacity_storage(), seen, (e, covered), plan)
}

/// [`further_tenure`] over `storage`, a fresh [`capacity_storage`] whose pool the caller reads once the tenure is
/// lost.
fn further_tenure_on(
    storage: &Storage<TestPlatform>,
    seen: &Capacity,
    (e, covered): (u32, &[u8]),
    plan: Warm,
) -> Tenure {
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let world = (&seen.records, &seen.medium);
    let tenure = warm_tenure_on(storage, world, (e, covered), &seen.judged, plan);
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
    tenure
}

/// Judges that the second tenure of a history of the unit capacity acknowledged the wide fill: its suffix holds
/// the fill's record, `recorded` records with those of the tenure's removals, in blocks that landed, and the
/// record, decoded from the media, names the fill's full key, one the first tenure never filled, in the slot and
/// the units the tenure's pool holds it in. That slot and those units are none that the first tenure's stored
/// record names for the absent entry, so a replay of a record that still names that entry keeps both.
fn judge_acknowledged(seen: &Capacity, recorded: u64) {
    assert_eq!(
        (seen.second.published, seen.recorded),
        (true, recorded),
        "the second tenure acknowledges the wide fill, and its suffix holds the fill's record"
    );
    let taken = (seen.written.as_ref()).expect(
        "a landed block of the second tenure's suffix holds the insert of the wide fill's key",
    );
    assert_eq!(
        seen.placed.as_ref(),
        Some(taken),
        "the landed record places the wide fill in the slot and the units the second tenure's pool holds it in"
    );
    assert!(
        taken.units.end - taken.units.start == u64::from(WIDE) && !taken.shares(&seen.absent),
        "the wide fill's record names {WIDE} units, and its slot and its units are none the stored record names \
         for the absent entry: {taken:?} beside {:?}",
        seen.absent
    );
}

/// Judges a history of the unit capacity that registers the defect, in the order of its steps. The second tenure
/// acknowledged the wide fill, its one record ([`judge_acknowledged`]). The third tenure's load refused the record
/// `Units` for a limit, and a host that restarts over the record drops its checkpoint ([`judge_dropped`]). The load
/// of the third tenure is judged before the host restarts, so its end is reported whatever the restart does.
fn judge_registered(seen: &Capacity) {
    judge_acknowledged(seen, 1);
    assert_eq!(
        (seen.third.outcome, seen.third.report.cause),
        refused_for_units(),
        "the third tenure's load counts the absent entry's unit beside the wide fill's {WIDE} and refuses the \
         record for its units"
    );
    judge_dropped(seen);
}

/// How a load ends that refuses its record for the unit capacity: `Unloadable(Units)`, for a limit.
fn refused_for_units() -> (MetadataOutcome, Option<LoadCause>) {
    (
        MetadataOutcome::Unloadable(crate::storage::recovery::LoadRefusal::Units),
        Some(LoadCause::Limit),
    )
}

/// Judges the host's end over a history of the unit capacity whose last load refused the record `Units` for a
/// limit. A host that restarts over the same record refuses its load the same way, its fallback drops the
/// checkpoint, and the record names no checkpoint, cut 0 and no suffix. Ahead of the restart the record named a
/// checkpoint and a suffix at cut 0, so the drop is judged by the checkpoint and the suffixes it clears, and the
/// cut reads 0 on both sides of it.
fn judge_dropped(seen: &Capacity) {
    use crate::host::fallback::{Fallback, reach_tests::Host};
    let refused = refused_for_units();
    let before = restart_tests::shard_now(&seen.records);
    assert!(
        before.checkpoint.is_some() && !before.ancestry.as_slice().is_empty() && before.cut == 0,
        "premise: ahead of the restart the record names a checkpoint and a suffix, at cut 0: {before:?}"
    );
    let (ended, cause, fallen) = Host::fallen((&seen.records, &seen.medium), &capacity_storage());
    assert_eq!(
        (ended, cause),
        refused,
        "a host that restarts over the same record refuses its load as the last tenure's did"
    );
    assert!(
        matches!(fallen, Fallback::Dropped(_)),
        "the host's fallback drops the checkpoint: {fallen:?}"
    );
    assert_eq!(
        restart_tests::shard_now(&seen.records),
        ShardRecord {
            attempts: before.attempts + 1,
            checkpoint: None,
            cut: 0,
            ancestry: crate::failover::records::Ancestry::default(),
            ..before
        },
        "behind the drop the record names no checkpoint, cut 0 and no suffix, and differs from the record ahead of \
         the restart by those and by the restart's one attempt"
    );
}

/// Judges that the second tenure of a history of the unit capacity refused the fill it attempted `History` ahead
/// of its acknowledgement. The refused publication returned the fill's early claims under its own hold, as
/// `storage::place_claim` states for a publication refused on intact tables: read ahead of any service of the fill
/// tables, no lease credit is in use and the index holds no additional-key claim. A service pass refunds whatever
/// place word remains, so the claims read behind it cannot tell a refusal that refunded none. The tenure's suffix
/// holds no record, no resident slot of its pool stores the fill's fingerprint, and behind the pool's service the
/// pool holds the claims of its 48 members of one unit each and no other, so the fill's slot and its units returned
/// as well.
fn judge_refused(seen: &Capacity) {
    assert_eq!(
        (seen.second.published, seen.second.refusal),
        (false, Some(FillPublishError::History)),
        "the second tenure refuses its fill ahead of its acknowledgement"
    );
    assert_eq!(
        seen.second.unserviced,
        Some((0, 0)),
        "the refused publication returned the fill's lease credits and its additional-key claim in the index under \
         its own hold, ahead of any service of the fill tables"
    );
    assert_eq!(
        (seen.recorded, seen.placed.is_none()),
        (0, true),
        "the refused fill is neither recorded in the tenure's suffix nor published in its pool"
    );
    assert_eq!(
        seen.claims,
        members_alone(48, 48),
        "the refused fill returned every claim: the pool holds its 48 members' and no other"
    );
}

/// Judges the retention rule on a history of the unit capacity: the third tenure's warm load ended `Open`, and the
/// tenure serves every judged key, the wide fill's among them where the second tenure acknowledged it.
fn judge_kept(seen: &Capacity) {
    let Tenure { outcome, lost, .. } = &seen.third;
    assert!(
        *outcome == MetadataOutcome::Open && lost.is_empty(),
        "a retained entry outside every damage set was lost on host loss: of the {} judged keys of a history of \
         the unit capacity, whose second tenure's fill was {}, the third tenure's warm load ended \
         {outcome:?} on undamaged media and keys {lost:?} do not serve their bytes",
        seen.judged.len(),
        if seen.second.published {
            "acknowledged"
        } else {
            "refused"
        },
    );
}

/// A tenure whose load omitted an entry refuses, ahead of its acknowledgement, a fill that would take a later load
/// of its record past the unit capacity, and the last successor loads warm and serves every judged key.
///
/// The first tenure publishes a checkpoint of 49 fills of one unit each. The second loads under a coverage that
/// holds key 1, so its conversion omits that entry and frees its unit while the stored record still names it. A
/// wide fill of 16 units beside the 48 restored entries would have a later load count 49 + 16 units against the
/// capacity of 64, so the tenure refuses it `History`: nothing is recorded or published, and the fill's claims
/// return.
#[test]
fn a_successor_that_omitted_an_entry_refuses_a_fill_that_takes_the_next_load_past_the_unit_capacity()
 {
    let seen = capacity_history((49, First::default()), (&[1], 1), [wide(), Warm::default()]);
    assert_eq!(
        seen.second.report.omitted, 1,
        "the second tenure's conversion omits the covered entry"
    );
    judge_refused(&seen);
    judge_kept(&seen);
}

/// The control of the omitted units in the unit bound: with the bound charging none of them
/// (`publication::UNCHARGED`), the second tenure of the same history acknowledges the wide fill, the third
/// tenure's load counts 49 + 16 units and refuses the record `Units`, and the retention rule fails by that load's
/// end. The acknowledgement is judged ahead of the retention rule, so a tenure that refused the fill fails the
/// control by another message than the one it expects, and so does a third load that refused the record for
/// another cause than a limit.
#[test]
#[should_panic(expected = "the third tenure's warm load ended Unloadable(Units)")]
fn negative_control_a_unit_bound_that_charges_no_omitted_unit_loses_the_record_to_the_next_load() {
    use crate::storage::publication::UNCHARGED;
    UNCHARGED.with(|plant| plant.set(true));
    let seen = capacity_history((49, First::default()), (&[1], 1), [wide(), Warm::default()]);
    UNCHARGED.with(|plant| plant.set(false));
    judge_acknowledged(&seen, 1);
    assert_eq!(
        seen.second.report.omitted, 1,
        "premise: the second tenure's conversion omits the covered entry"
    );
    assert_eq!(
        (seen.third.outcome, seen.third.report.cause),
        refused_for_units(),
        "premise: the third tenure's load refuses the record for its units, for a limit"
    );
    judge_kept(&seen);
}

/// The same history with one checkpointed fill fewer ends at the unit capacity and within it: the second tenure
/// restores 47 entries, omits the covered one and acknowledges the wide fill, and a later load counts 48 + 16
/// units, the capacity of 64 itself: it reads all 49 entries, omits the covered one and installs 48. The bound
/// admits a sum equal to the capacity, as that load does.
#[test]
fn a_fill_beside_an_omitted_entry_that_brings_the_next_load_to_the_unit_capacity_is_served() {
    let seen = capacity_history((48, First::default()), (&[1], 1), [wide(), Warm::default()]);
    assert_eq!(
        seen.second.report.omitted, 1,
        "the second tenure's conversion omits the covered entry"
    );
    judge_acknowledged(&seen, 1);
    judge_kept(&seen);
    assert_eq!(
        (seen.third.report.installed, seen.third.report.omitted),
        (48, 1),
        "the third tenure's load stands at the unit capacity: the wide fill and 47 entries beside the omitted one"
    );
}

/// The unit capacity is the pool's payload units less its reserve, and neither its slot count nor its payload
/// units less one. The history at the capacity runs with every tenure on the same pool of 65 payload units and 64
/// slots under a reserve of two, so a unit capacity of 63. The second tenure restores 47 entries, omits the covered
/// one and attempts the wide fill, which would have a later load count 47 + 1 + 16 units, the slot count itself,
/// against 63. It refuses the fill `History`, where the tenure of the same history under a reserve of one
/// acknowledges it. The fill's reservation succeeds, 16 units of the 18 free, which leaves the reserve; the
/// fixture's fill panics where a reservation is refused, so the refusal is the publication's. The third tenure
/// loads warm and serves every judged key.
#[test]
fn a_fill_at_the_slot_count_is_refused_under_a_reserve_that_leaves_a_unit_capacity_below_it() {
    RESERVE.with(|reserve| reserve.set(2));
    let seen = capacity_history((48, First::default()), (&[1], 1), [wide(), Warm::default()]);
    RESERVE.with(|reserve| reserve.set(1));
    assert_eq!(
        seen.second.report.omitted, 1,
        "the second tenure's conversion omits the covered entry"
    );
    assert_eq!(
        (seen.second.published, seen.second.refusal),
        (false, Some(FillPublishError::History)),
        "under a reserve of two the second tenure refuses, ahead of its acknowledgement, the fill that brings a \
         later load to 64 units"
    );
    assert_eq!(
        (seen.recorded, seen.placed.is_none()),
        (0, true),
        "the refused fill is neither recorded in the tenure's suffix nor published in its pool"
    );
    assert_eq!(
        seen.claims,
        members_alone(47, 47),
        "the refused fill returned every claim: the pool of 65 payload units and 64 slots holds its 47 members' \
         and no other"
    );
    judge_kept(&seen);
    assert_eq!(
        (seen.third.report.installed, seen.third.report.omitted),
        (47, 1),
        "the third tenure's load counts 48 units within the capacity of 63, omits the covered entry and installs \
         47"
    );
}

/// The unit bound charges a live-only entry. The first tenure publishes key 1 under an untrusted clock reading, so
/// its stored pair is absent, and 48 more fills; every load omits key 1's entry and frees its unit, while the
/// stored record names it and a later load's final rule counts it. The second tenure refuses the wide fill, and the
/// third, which omits the entry again, loads warm and serves every judged key.
#[test]
fn a_successor_that_omitted_a_live_only_entry_refuses_a_fill_past_the_unit_capacity() {
    let first = First {
        live_only: true,
        ..First::default()
    };
    let seen = capacity_history((49, first), (&[], 1), [wide(), Warm::default()]);
    assert_eq!(
        seen.second.report.omitted, 1,
        "the second tenure's conversion omits the live-only entry"
    );
    judge_refused(&seen);
    judge_kept(&seen);
    assert_eq!(
        seen.third.report.omitted, 1,
        "the third tenure's conversion omits the live-only entry again"
    );
}

/// The unit bound charges an entry that expired at every later reading, which a later load under a wider reading
/// restores. The first tenure publishes key 1 with a live deadline, so its stored pair names a deadline, and 48
/// more fills. The second tenure's clock reads an earliest bound past that deadline: its conversion omits the entry
/// as expired at every later reading and frees its unit, and the tenure refuses the wide fill. The third tenure's
/// clock reads the same instant under a wider reading, whose earliest bound lies below the deadline: its load
/// restores the entry as a member that holds its unit, 49 members of 49 units in all, ends `Open` and serves
/// every judged key.
#[test]
fn a_successor_that_omitted_an_expired_entry_refuses_a_fill_past_the_unit_capacity() {
    let first = First {
        expiring: true,
        ..First::default()
    };
    // The pair's deadline lies one millisecond short of `SOON` past the fixture's earliest bound. Both readings
    // hold the instant `SOON` past it: the narrow one from half a millisecond under it, past the deadline, and the
    // wide one from two milliseconds under it, below the deadline.
    let (narrow, wider) = ((500_000, 500_000), (2_000_000, 2_000_000));
    let second = Warm {
        wall: Some((SOON, narrow)),
        ..wide()
    };
    let third = Warm {
        wall: Some((SOON, wider)),
        ..Warm::default()
    };
    let seen = capacity_history((49, first), (&[], 1), [second, third]);
    assert_eq!(
        seen.second.report.omitted, 1,
        "the second tenure's conversion omits the expired entry"
    );
    judge_refused(&seen);
    judge_kept(&seen);
    assert_eq!(
        (seen.third.report.omitted, seen.third.report.installed),
        (0, 49),
        "the third tenure's load restores the entry the second omitted, as a member that holds its unit"
    );
    assert_eq!(
        seen.last,
        Some(members_alone(49, 49)),
        "the restored entry is a member that holds its unit: 49 members of 49 units"
    );
}

/// Each tenure of a chain of two that inherit charges the entry its own load omitted. The second and the third
/// tenure each load the first tenure's checkpoint under a coverage that holds key 1, omit that entry and refuse
/// the wide fill; neither publishes a checkpoint, so the stored record names the first tenure's throughout. Each
/// reserves four blocks for its suffix, so the three suffixes stay within the layout's delta region. The fourth
/// tenure loads warm and serves every judged key.
#[test]
fn each_of_two_successors_that_omitted_an_entry_refuses_a_fill_past_the_unit_capacity() {
    let inheriting = Warm {
        reserve: Some(4),
        ..wide()
    };
    let seen = capacity_history((49, First::default()), (&[1], 1), [inheriting; 2]);
    judge_refused(&seen);
    assert_eq!(
        (
            seen.third.outcome,
            seen.third.report.omitted,
            &seen.third.lost
        ),
        (MetadataOutcome::Open, 1, &Vec::new()),
        "the third tenure's load omits the covered entry, and the tenure serves every judged key"
    );
    assert_eq!(
        (seen.third.published, seen.third.refusal),
        (false, Some(FillPublishError::History)),
        "the third tenure refuses the wide fill ahead of its acknowledgement"
    );
    assert_eq!(
        seen.third.unserviced,
        Some((0, 0)),
        "the third tenure's refused publication returned the fill's lease credits and its additional-key claim in \
         the index under its own hold, ahead of any service of the fill tables"
    );
    assert_eq!(
        seen.last,
        Some(members_alone(48, 48)),
        "the third tenure's refused fill returned every claim: the pool holds its 48 members' and no other"
    );
    let fourth = further_tenure(&seen, (6, &[1]), Warm::default());
    assert_eq!(
        (fourth.outcome, fourth.lost),
        (MetadataOutcome::Open, Vec::new()),
        "the fourth tenure loads warm and serves every judged key"
    );
}

/// The plans of a chain of two tenures that inherit, of which the second acknowledges the wide fill at the unit
/// capacity and the third runs `step`. Each reserves four blocks for its suffix, so the three suffixes stay within
/// the layout's delta region.
fn wide_then(step: Warm) -> [Warm; 2] {
    let reserve = Some(4);
    [Warm { reserve, ..wide() }, Warm { reserve, ..step }]
}

/// The unit bound counts a restored member by its units. The second tenure of the history at the capacity
/// acknowledges the wide fill. The third loads the first tenure's checkpoint and the second's suffix: it omits the
/// covered entry and restores 48 members, 47 of one unit and the wide one of 16, 63 units in 48 extent rows. A fill
/// of one unit would have a later load count 63 + 1 + 1 units against the capacity of 64, so the tenure refuses it
/// `History`, where a bound that counted rows or entries would admit it, and the fill's claims return.
#[test]
fn a_successor_that_restored_a_wide_member_refuses_a_fill_of_one_unit_past_the_unit_capacity() {
    let third = Warm {
        alone: Some(49),
        ..Warm::default()
    };
    let seen = capacity_history((48, First::default()), (&[1], 1), wide_then(third));
    judge_acknowledged(&seen, 1);
    assert_eq!(
        (
            seen.third.outcome,
            seen.third.report.installed,
            seen.third.report.omitted,
            &seen.third.lost
        ),
        (MetadataOutcome::Open, 48, 1, &Vec::new()),
        "the third tenure's load omits the covered entry, restores the wide fill and serves every judged key"
    );
    assert_eq!(
        (seen.third.published, seen.third.refusal),
        (false, Some(FillPublishError::History)),
        "the third tenure refuses a fill of one unit ahead of its acknowledgement"
    );
    assert_eq!(
        seen.last,
        Some(members_alone(48, 63)),
        "the refused fill returned every claim: the pool holds its 48 members' 63 units and no other"
    );
}

/// A refill at a refusing unit bound leaves its incumbent's units. The third tenure of the same chain refills key
/// 3, a member of one unit, with other bytes of the same length: the publication leaves 63 - 1 + 1 units, a later
/// load counts 64 with the omitted entry's, the capacity itself, and the tenure acknowledges the refill, where a
/// bound that kept the incumbent's unit would refuse it. The fourth tenure loads warm and serves every judged key,
/// key 3 by the bytes its refill published: a load that rebuilt the incumbent's entry in the refill's place would
/// serve the first fill's bytes.
#[test]
fn a_refill_at_a_refusing_unit_bound_leaves_its_incumbents_units_and_fits() {
    let third = Warm {
        alone: Some(3),
        changed: true,
        ..Warm::default()
    };
    let seen = capacity_history((48, First::default()), (&[1], 1), wide_then(third));
    judge_acknowledged(&seen, 1);
    assert_eq!(
        (seen.third.published, seen.third.refusal),
        (true, None),
        "the third tenure acknowledges the refill of a member at the unit capacity"
    );
    assert_eq!(
        seen.last,
        Some(members_alone(48, 63)),
        "the refill left 48 members of 63 units"
    );
    let fourth = Warm {
        serves: Some(3),
        ..Warm::default()
    };
    let fourth = further_tenure(&seen, (6, &[1]), fourth);
    assert_eq!(
        (fourth.outcome, fourth.lost),
        (MetadataOutcome::Open, Vec::new()),
        "the fourth tenure loads warm and serves every judged key, key 3 by the bytes its refill published"
    );
}

/// A removal lowers the membership's units by the units of the member it removes. The third tenure of the same
/// chain removes the wide fill it restored, by `Storage::remove`, and fills key 49, of one unit: its pool then
/// holds 48 members of one unit each and its unit counter reads 48, where a counter lowered by the removed
/// member's extent rows would read 63. The fourth tenure is judged by the keys that stand behind that removal
/// and that fill: it loads warm without the wide member and serves each of them, key 49 among them.
#[test]
fn a_removal_of_a_wide_member_lowers_the_membership_units_by_its_units() {
    let third = Warm {
        evict: Some(WIDE_KEY),
        alone: Some(49),
        ..Warm::default()
    };
    let seen = capacity_history((48, First::default()), (&[1], 1), wide_then(third));
    judge_acknowledged(&seen, 1);
    assert_eq!(
        (seen.third.evicted, seen.third.published, seen.third.refusal),
        (true, true, None),
        "the third tenure's removal of the wide member is recorded, and its fill of one unit is acknowledged"
    );
    judge_kept(&seen);
    assert_eq!(
        seen.last,
        Some(members_alone(48, 48)),
        "the removal and the fill left 48 members of one unit each"
    );
    let mut seen = seen;
    seen.judged.retain(|&n| n != WIDE_KEY);
    seen.judged.push(49);
    let fourth = further_tenure(&seen, (6, &[1]), Warm::default());
    assert_eq!(
        (fourth.outcome, fourth.lost, fourth.report.installed),
        (MetadataOutcome::Open, Vec::new(), 48),
        "the fourth tenure restores 48 entries, the removed wide member none of them, and serves every key that \
         stands behind the third tenure's removal and fill"
    );
}

/// The unit bound charges an omitted entry by the units of its extents. The first tenure publishes a checkpoint of
/// 48 fills of one unit each and the wide fill of 16. The second loads under a coverage that holds the wide
/// fill's key: its conversion omits that one entry and frees its 16 units while the stored record still names it.
/// A fill of one unit beside the 48 restored entries would have a later load count 48 + 1 + 16 units against the
/// capacity of 64, so the tenure refuses it `History`, where a bound that counted omitted entries would admit it.
/// The third tenure omits the entry again, loads warm and serves every judged key.
#[test]
fn a_successor_that_omitted_a_wide_entry_refuses_a_fill_of_one_unit_past_the_unit_capacity() {
    let first = First {
        wide: true,
        ..First::default()
    };
    let second = Warm {
        alone: Some(49),
        ..Warm::default()
    };
    let covered = (&[WIDE_KEY][..], WIDE_KEY);
    let seen = capacity_history((48, first), covered, [second, Warm::default()]);
    assert_eq!(
        seen.second.report.omitted, 1,
        "the second tenure's conversion omits the covered wide entry"
    );
    judge_refused(&seen);
    judge_kept(&seen);
    assert_eq!(
        (seen.third.report.omitted, seen.third.report.installed),
        (1, 48),
        "the third tenure's conversion omits the wide entry again"
    );
}

/// A refill that grows its member is charged the units it adds. On the history whose second tenure omits the wide
/// entry and its 16 units and restores 48 members of one unit each, the tenure refills key 3 with a body of two
/// units. The publication would leave 48 - 1 + 2 units, and a later load would count 49 + 16 against the capacity
/// of 64, so the tenure refuses it `History`, where a bound that lowered the membership by the candidate's units
/// in place of its incumbent's would stand at 48 + 16 and admit it. The refused refill leaves no record, the pool
/// holds key 3 in the slot and the one unit the first tenure's checkpoint names for it, and the fill's claims
/// return. The third tenure loads warm and serves every judged key, key 3 by the bytes its first fill published.
#[test]
fn a_refill_that_grows_its_member_past_the_unit_capacity_is_refused_and_leaves_its_incumbent() {
    let first = First {
        wide: true,
        ..First::default()
    };
    let second = Warm {
        alone: Some(3),
        grown: true,
        ..Warm::default()
    };
    let covered = (&[WIDE_KEY][..], WIDE_KEY);
    let seen = capacity_history((48, first), covered, [second, Warm::default()]);
    assert_eq!(
        seen.second.report.omitted, 1,
        "the second tenure's conversion omits the covered wide entry"
    );
    assert_eq!(
        (seen.second.published, seen.second.refusal),
        (false, Some(FillPublishError::History)),
        "the second tenure refuses, ahead of its acknowledgement, a refill that grows a member of one unit to two"
    );
    let kept = (seen.placed.as_ref()).expect("the second tenure's pool holds key 3");
    assert_eq!(
        (seen.recorded, Some(kept), kept.units.end - kept.units.start),
        (0, seen.written.as_ref(), 1),
        "the refused refill is not recorded, and the pool holds key 3 in the slot and the one unit the first \
         tenure's checkpoint names for it"
    );
    assert_eq!(
        seen.claims,
        members_alone(48, 48),
        "the refused refill returned every claim: the pool holds its 48 members' and no other"
    );
    judge_kept(&seen);
}

/// An invalidation at a refusing unit bound is not refused. The second tenure of the history whose wide fill the
/// bound refuses invalidates key 3 first: the invalidation removes the entry and its record lands, the membership
/// holds 47 units, and the wide fill then brings a later load to 47 + 1 + 16 units, the capacity itself, and is
/// acknowledged. The third tenure replays the removal and serves every judged key, the wide fill's among them.
#[test]
fn an_invalidation_at_a_refusing_unit_bound_removes_its_entry_and_the_fill_then_fits() {
    let second = Warm {
        remove: Some(3),
        ..wide()
    };
    let seen = capacity_history((49, First::default()), (&[1], 1), [second, Warm::default()]);
    assert!(
        seen.second.removed,
        "the second tenure's invalidation removes its entry"
    );
    judge_acknowledged(&seen, 2);
    judge_kept(&seen);
}

/// A removal at a refusing unit bound is not refused: the same history with key 3 removed by `Storage::remove` in
/// place of the invalidation. The removal is recorded, the membership holds 47 units, and the wide fill at the
/// capacity itself is acknowledged and served.
#[test]
fn a_removal_at_a_refusing_unit_bound_removes_its_entry_and_the_fill_then_fits() {
    let second = Warm {
        evict: Some(3),
        ..wide()
    };
    let seen = capacity_history((49, First::default()), (&[1], 1), [second, Warm::default()]);
    assert!(
        seen.second.evicted,
        "the second tenure's removal is recorded"
    );
    judge_acknowledged(&seen, 2);
    judge_kept(&seen);
}

/// The omitted units return to zero at the store step behind the tenure's own Publish. The second tenure publishes
/// a checkpoint of its 48 members and runs one store step of its suffix, whose read names that checkpoint and
/// suffixes of this tenure alone: a replay of that record rebuilds no entry the tenure's load omitted. The wide
/// fill then leaves a later load 48 + 16 units, the capacity itself, and is acknowledged, where the same fill with
/// the omitted unit still charged would be refused. The third tenure loads the second's checkpoint and serves
/// every judged key, the wide fill's among them.
#[test]
fn a_successor_charges_no_omitted_unit_behind_the_store_step_of_its_own_checkpoint() {
    let second = Warm {
        checkpoint: true,
        ..wide()
    };
    let seen = capacity_history((49, First::default()), (&[1], 1), [second, Warm::default()]);
    assert_eq!(
        (seen.second.report.omitted, seen.third.report.omitted),
        (1, 0),
        "the second tenure's conversion omits the covered entry, which the checkpoint the third loads lacks"
    );
    judge_acknowledged(&seen, 1);
    judge_kept(&seen);
}

/// The omitted units stay behind a store step over a foreign read. The second tenure runs one store step of its
/// suffix with the first tenure's starting read, which the step refuses `Tenure`: the stored record still names the
/// first tenure's checkpoint, so the tenure refuses the wide fill as it does with no step.
#[test]
fn a_successor_charges_its_omitted_units_behind_a_store_step_over_a_foreign_read() {
    let second = Warm {
        foreign_step: true,
        ..wide()
    };
    let seen = capacity_history((49, First::default()), (&[1], 1), [second, Warm::default()]);
    judge_refused(&seen);
    judge_kept(&seen);
}

/// The omitted units stay charged behind a removal, and behind the tenure's own Publish until the store step of
/// its suffix. Each of two histories attempts a fill that the bound refuses only while it charges the omitted
/// unit.
///
/// In the first, the second tenure removes key 3, runs its pool's service and acknowledges the wide fill at
/// 47 + 1 + 16 units, the capacity itself. A fill of one unit then would have a later load count 63 + 1 + 1 units,
/// so the tenure refuses it `History`; with no omitted unit charged the same fill would stand at 64 and be
/// acknowledged. In the second, the second tenure publishes a checkpoint of its 48 members and attempts the wide
/// fill ahead of the store step: the log has read no record of the tenure's own checkpoint yet, so it refuses the
/// fill at 48 + 16 + 1. Behind the step the tenure acknowledges the same fill at 48 + 16. In both, the refused
/// fill leaves no record and returns its claims, and the third tenure loads warm and serves every judged key.
#[test]
fn a_successor_charges_its_omitted_units_behind_a_removal_and_behind_its_publish_until_the_store_step()
 {
    let second = Warm {
        evict: Some(3),
        serviced: true,
        last: Some(50),
        ..wide()
    };
    let seen = capacity_history((49, First::default()), (&[1], 1), [second, Warm::default()]);
    assert!(
        seen.second.evicted,
        "the second tenure's removal is recorded"
    );
    judge_acknowledged(&seen, 2);
    assert_eq!(
        seen.claims,
        members_alone(48, 63),
        "the fill refused behind the removal returned every claim: the pool holds its 48 members' 63 units and \
         no other"
    );
    judge_kept(&seen);

    let second = Warm {
        checkpoint: true,
        unstepped: Some(WIDE_KEY),
        ..wide()
    };
    let seen = capacity_history((49, First::default()), (&[1], 1), [second, Warm::default()]);
    judge_acknowledged(&seen, 1);
    assert_eq!(
        seen.claims,
        members_alone(49, 64),
        "the fill refused ahead of the store step returned every claim: the pool holds its 49 members' 64 units \
         and no other"
    );
    judge_kept(&seen);
}

/// The omitted units return to zero where the tenure opens its suffix again over the record of its own Publish.
/// The second tenure publishes a checkpoint of its 48 members and attempts the wide fill, which it refuses at
/// 48 + 16 + 1 units: its log has read no record of that checkpoint. It runs no `suffix_step`. It opens its suffix
/// again through `open_suffix` over the record the Publish committed, which names that checkpoint and suffixes of
/// this tenure alone; the opening finds the log open and tells it what the record names. The tenure then
/// acknowledges the same fill at 48 + 16 units, the capacity itself. The third tenure loads the second's checkpoint
/// and serves every judged key, the wide fill's among them.
#[test]
fn a_successor_charges_no_omitted_unit_behind_an_opening_over_the_record_of_its_own_checkpoint() {
    let second = Warm {
        checkpoint: true,
        unstepped: Some(WIDE_KEY),
        reopen: true,
        ..wide()
    };
    let seen = capacity_history((49, First::default()), (&[1], 1), [second, Warm::default()]);
    assert_eq!(
        (seen.second.report.omitted, seen.third.report.omitted),
        (1, 0),
        "the second tenure's conversion omits the covered entry, which the checkpoint the third loads lacks"
    );
    judge_acknowledged(&seen, 1);
    judge_kept(&seen);
}

/// Known defect, registered: the property this history breaks refuses its fill `History` ahead of the fill's
/// acknowledgement, so that the last successor loads warm and serves every judged key. A tenure whose load took a
/// suffix block it misread for the unflushed tail acknowledges the fill instead, which takes the next load of its
/// record past the unit capacity, and the host's fallback then drops the checkpoint. The unit bound charges the
/// entries a load's conversion omitted and no block a load misread, so the fill is acknowledged.
///
/// The first tenure holds the lowest unit reserved, publishes a checkpoint of 48 fills of one unit each above it,
/// opens its suffix, returns the reserved unit and acknowledges the fill of key 49 into that one-unit hole; the
/// fill's record lands in the first block of the suffix, at its certified end. The second tenure's read of that
/// block gets `Fault::CorruptSuccess`: its load reads the block as the suffix's tail, reports no damage, omits
/// nothing and installs 48 entries, and the tenure acknowledges a wide fill of 16 units. A later load, with no
/// fault, reads the block and counts 48 + 1 + 16 units against the capacity of 64.
#[test]
fn a_successor_that_misread_a_suffix_block_acknowledges_a_fill_the_next_load_refuses_for_its_units()
{
    let first = First {
        hole: true,
        after: 1,
        ..First::default()
    };
    let second = Warm {
        misread: 1,
        ..wide()
    };
    let seen = capacity_history((48, first), (&[], 49), [second, Warm::default()]);
    let load = seen.second.report;
    assert_eq!(
        (
            load.suffix_tails,
            load.suffix_damage,
            load.failed_units,
            load.omitted
        ),
        (1, 0, 0, 0),
        "the second tenure's load reads the misread block as the one suffix's tail, reports no damage and omits \
         no entry"
    );
    judge_registered(&seen);
}

/// The same history with one checkpointed fill fewer ends at the unit capacity and within it: the second tenure
/// restores 47 entries behind the misread block and acknowledges the wide fill, and a later load reads the block
/// and counts 47 + 1 + 16 units, the capacity of 64 itself: it installs all 49 entries. Key 48, whose record the
/// misread block held, is not judged.
#[test]
fn a_fill_behind_a_misread_suffix_block_that_brings_the_next_load_to_the_unit_capacity_is_served() {
    let first = First {
        hole: true,
        after: 1,
        ..First::default()
    };
    let second = Warm {
        misread: 1,
        ..wide()
    };
    let seen = capacity_history((47, first), (&[], 48), [second, Warm::default()]);
    assert_eq!(
        seen.second.report.omitted, 0,
        "the second tenure's conversion omits no entry"
    );
    judge_acknowledged(&seen, 1);
    judge_kept(&seen);
    assert_eq!(
        (seen.third.report.installed, seen.third.report.omitted),
        (49, 0),
        "the third tenure's load stands at the unit capacity: the wide fill, the misread fill and 47 entries"
    );
}

/// Known defect, registered: the property this history breaks refuses its fill `History` ahead of the fill's
/// acknowledgement, so that the last successor loads warm and serves every judged key. A tenure whose load found an
/// entry superseded that an earlier tenure's load omitted acknowledges the fill instead, once it removed the fill
/// that superseded the entry, which takes the next load of its record past the unit capacity, and the host's
/// fallback then drops the checkpoint. The unit bound charges the entries the tenure's own conversion omitted and
/// no entry its replay found superseded, so the fill is acknowledged.
///
/// The first tenure publishes a checkpoint of 49 fills of one unit each. The second loads under a coverage that
/// holds key 1, omits that entry and acknowledges the fill of key 50 into the unit the entry names. A load of that
/// record, the third tenure's, supersedes key 1's entry by key 50's insert: its conversion omits nothing and it
/// installs 49 entries. The fourth tenure loads the same way, so its log charges no unit. It removes key 50, runs
/// its pool's service, as an owner does between its operations (without it the removed member's unit has not
/// returned and the wide fill's reservation ends `CleanReserve`), and acknowledges a wide fill of 16 units in a
/// slot and units that key 1's entry does not name. A later load, with no fault, excludes key 50's insert by its
/// removal, counts key 1's entry again and 49 + 16 units against the capacity of 64. In this history the removal
/// and the fill fall in the tenure whose load found the entry superseded. Where the removal falls in an earlier
/// tenure than the fill, the later tenure's own conversion sees the entry again, omits it and charges it.
#[test]
fn a_successor_that_found_an_omitted_entry_superseded_acknowledges_a_fill_the_next_load_refuses_for_its_units()
 {
    let reserve = Some(4);
    let second = Warm {
        alone: Some(50),
        reserve,
        ..Warm::default()
    };
    let seen = capacity_history((49, First::default()), (&[1], 1), [second, Warm::default()]);
    assert_eq!(
        (seen.second.report.omitted, seen.second.published),
        (1, true),
        "the second tenure's conversion omits the covered entry, and the tenure acknowledges the fill of key 50"
    );
    let over =
        (seen.written.as_ref()).expect("premise: the second tenure's suffix holds key 50's insert");
    assert_eq!(
        (seen.placed.as_ref(), &over.units),
        (Some(over), &seen.absent.units),
        "premise: the fill of key 50 holds the unit the omitted entry names"
    );
    let plain = seen.third.report;
    assert_eq!(
        (
            seen.third.outcome,
            plain.omitted,
            plain.installed,
            &seen.third.lost
        ),
        (MetadataOutcome::Open, 0, 49, &Vec::new()),
        "a load of the second tenure's record supersedes the omitted entry, so its conversion omits nothing"
    );
    let storage = capacity_storage();
    let plan = Warm {
        evict: Some(50),
        serviced: true,
        reserve,
        ..wide()
    };
    let fourth = further_tenure_on(&storage, &seen, (6, &[1]), plan);
    let load = fourth.report;
    assert_eq!(
        (fourth.outcome, load.omitted, load.installed, &fourth.lost),
        (MetadataOutcome::Open, 0, 49, &Vec::new()),
        "the fourth tenure's load omits nothing either, so its unit bound charges nothing"
    );
    assert_eq!(
        (fourth.evicted, fourth.published, fourth.refusal),
        (true, true, None),
        "the fourth tenure's removal of key 50 is recorded, and it acknowledges the wide fill"
    );
    let wide =
        located(&storage, WIDE_KEY).expect("the fourth tenure's pool holds the wide fill's key");
    assert!(
        wide.units.end - wide.units.start == u64::from(WIDE) && !wide.shares(&seen.absent),
        "premise: the wide fill holds {WIDE} units, and its slot and its units are none the omitted entry names: \
         {wide:?} beside {:?}",
        seen.absent
    );
    assert_eq!(
        claims(&storage),
        members_alone(49, 64),
        "the fourth tenure's pool holds 49 members of 64 units, the unit capacity itself"
    );
    let fifth = further_tenure(&seen, (7, &[1]), Warm::default());
    assert_eq!(
        (fifth.outcome, fifth.report.cause),
        refused_for_units(),
        "the fifth tenure's load counts the omitted entry's unit again beside 48 entries and the wide fill's \
         {WIDE}, and refuses the record for its units"
    );
    judge_dropped(&seen);
}
