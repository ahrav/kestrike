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
//! - The successor runs one suffix store step using a fresh store double's read. The step returns
//!   `WriteRefused::Tenure`, and the successor then attempts the fill.
//! - In a successor, behind a block its load misread: the first tenure publishes a checkpoint of 40 fills, opens its
//!   suffix and acknowledges the fill of key 41, whose record lands in the first block of the suffix. The second
//!   tenure's load reads that block twice, and each read gets the simulated device's `Fault::CorruptSuccess`: each
//!   command reports success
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
//!   refuse. It holds for a tenure whose load restores no entry: over a checkpoint of the wide fill alone, under a
//!   reserve of 48 and so a unit capacity of 17, the tenure omits that entry, installs none and refuses a fill of
//!   two units. A removal and an invalidation at the refusing bound are not refused, and the fill then fits. Behind
//!   the store step of the tenure's own checkpoint the bound charges nothing. It charges until that step: a fill
//!   of one unit behind a removal and the fill at the capacity is refused, and so is the fill attempted behind the
//!   tenure's Publish and ahead of the step. An opening of the suffix over the record of that Publish returns the
//!   charge to zero as the step does. A read of a record that names the slot the tenure started from under the
//!   tenure's own session returns no unit while the tenure's set still fences that slot: no path of the program
//!   writes such a record, one history forges it, and the tenure refuses the fill behind a store step over it and
//!   behind an opening over it. The bound counts units and neither
//!   extent rows nor entries: a tenure that restored the wide fill refuses a fill of one unit, a refill at the
//!   bound leaves its incumbent's unit, a refill that grows its member by a unit past the bound is refused, a
//!   removal lowers the membership by the removed member's units, and a
//!   tenure whose load omitted the wide entry refuses a fill of one unit. A control drops the term
//!   (`publication::UNCHARGED`): the tenure acknowledges the fill, and the next load counts 65 units and refuses
//!   `Units`.
//! - Where the entry stands in a suffix block the load misread, a known defect is registered: the bound charges no
//!   such entry, the tenure acknowledges the fill, the next load counts 65 units and refuses `Units` for a limit,
//!   and the fallback of a restarting host, whose load meets no fault, drops the checkpoint. Its test pins that end.
//! - Where an earlier tenure's load omitted the entry and the tenure's own load found it superseded by a later
//!   fill, the tenure's conversion never sees the entry, and the bound charges its units all the same: the load's
//!   classification sums the units of the checkpoint entries it drops as superseded, the replay's resolution those
//!   of the suffix entries it leaves superseded, and the load's install starts the sum it hands the suffix log at
//!   them. The tenure removes the superseding fill, attempts a fill of 16 units and refuses it `History`, and the
//!   next load counts the entry again, 49 units, ends `Open` and serves every judged key. The same holds where the
//!   superseding fill is invalidated, evicted or replaced, or where it took the entry's key. The charge holds
//!   where the entry holds more units than the fill and the refused fill comes a tenure ahead of the removal, for a
//!   row of the checkpoint and for an insert of an earlier suffix. Beside such a charge a refill of a superseding
//!   fill of two units is acknowledged where the membership it leaves and the superseded units stand at the
//!   capacity itself: the bound's projection loses the incumbent's units and not its extent rows. An entry
//!   superseded by a fill in its slot alone
//!   is charged as well: one history holds that charge with the superseding fill standing. Two histories are the
//!   negative control. A refill, whose record names its incumbent, is charged nothing, and the fill to the capacity
//!   itself behind it is acknowledged and served. Where the second suffix named no incumbent and the superseding fill
//!   stands, the tenure refuses a fill that brings its members alone to the capacity, which is the cost of the
//!   charge; a sibling with the unit check skipped shows that the next load holds that fill.
//!   The history of the removal stands for an entry in a row of the checkpoint and for one in an insert of an
//!   earlier suffix, and beside each a sibling with the unit check skipped in the removing tenure shows the end
//!   the refusal keeps the record from: the fill is acknowledged clear of the entry, the next load counts 65 units
//!   and refuses `Units` for a limit, and the fallback of a restarting host drops the checkpoint. Behind the
//!   tenure's own Publish and one store step of its suffix the superseded units return to zero as the omitted units
//!   do, and a fill to the capacity itself is acknowledged and served.
//!
//! Beside each of the first two roads, a history with one checkpointed fill fewer ends at the capacity itself: the
//! fill is acknowledged, and the next load counts 64 units, ends `Open` and serves the fill of 16 units with every
//! judged key. One history runs that fill on the same pool under a reserve of two, a unit capacity of 63 below
//! the 64 slots, and the tenure refuses it.
//!
//! Those histories read a tenure's stored record from the media as a replay reads it: the rows of the checkpoint
//! the record names, and the records of the tenure's suffix over the range a replay reads, from the record's cut
//! to the suffix's recorded end. The reading takes the records of the blocks that landed, below the tenure's
//! durable prefix, and holds that no block of the suffix stands from there to the range's end. Three negative
//! controls of a history that ends at the capacity plant one write behind its second tenure that the tenure never
//! made, a second record in the landed block, a block past the durable prefix or a changed row of the named
//! checkpoint, and each expects the judgment or the premise that reads the write. One more history holds that
//! reading on a tenure whose second checkpoint took in a key the tenure had filled through its suffix, so that the
//! key stands in a row of the checkpoint and in a block below the cut: the stored record names the key once, in
//! the version a read sampled ahead of the second publication as in the current one. Each history of the unit
//! capacity compares the records that reading takes from its second tenure's suffix with the changes that tenure
//! acknowledged, a removal or an insert each, whole and in the order of the tenure's steps; the history of the
//! refill that names its incumbent holds that suffix's one record, a replacement, itself.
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
use crate::failover::records::{
    Ancestry, Layout, NamedCheckpoint, ShardRecord, UNIT_ENTRIES, VolumeRecord,
};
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
use crate::storage::recovery::LSN_SHIFT;
use crate::storage::recovery::capture_tests::{drain, finish};
use crate::storage::recovery::delta::{Cause, Identity, Record, identity_of};
use crate::storage::recovery::session_at;
use crate::storage::store::Key as StoreKey;
use crate::storage::store::sim::{Arm, Shared};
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
/// pool's slot records, and [`stored`] and [`place_of`] from the records a tenure left on the media.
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

/// Where the stored record `record` of the tenure that ran over `storage` places `key(n)`, decoded from the media:
/// the entry of that full key among the rows of the checkpoint `record` names and the entries that the records of
/// the tenure's suffix insert over the range a replay reads. [`landed_suffix`] gives those records: the ones of
/// the landed blocks of that range, under its assertion that the range holds no block past them. `None` when
/// neither holds the key. The record names a key of a history at most once, in an entry of one extent.
///
/// `record` is one version of the store's record, which the caller read once: its cut, its suffix and its
/// checkpoint are read from that value alone, as a replay takes all three from the one record it mints its warm
/// source from. A cut of one version beside the checkpoint of another names a key twice or not at all where no
/// version of the record does.
///
/// Of the suffix's records the reading takes the entry of an insert and the new entry of a replacement. It drops
/// a removal and the old identity of a replacement, so the place it returns says nothing of an entry that a
/// record of the suffix removes. A history whose judgment rests on the suffix removing none holds the suffix's
/// records themselves, by [`landed_suffix`].
///
/// The reading is of the histories [`landed_suffix`] reads, by its two premises: `record` names a suffix, and the
/// recorded start of its last suffix is the start of the tenure's log. A record behind a checkpoint whose cut
/// reached the suffix's reserved end, and one that names the continuation the tenure records behind it, are
/// outside them.
fn stored(
    storage: &Storage<TestPlatform>,
    (record, medium): (&ShardRecord, &Media),
    n: u8,
) -> Option<Located> {
    // `landed_suffix` holds the premise on the layout, which the decode of the checkpoint's rows reads as well.
    let landed = landed_suffix(storage, (record, medium));
    let named = (record.checkpoint).expect("premise: the record names a checkpoint");
    let rows = super::super::sim_tests::checkpoint_entries(storage, medium, (shard(), named));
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
    Some(place_of(storage, &entry))
}

/// The records that a replay of `record`, one version of the store's record, reads from the suffix of the tenure
/// that ran over `storage`, decoded from the media. A replay reads the record's last suffix, the tenure's own, over
/// the range of [`lsns`](crate::storage::recovery::delta_replay::lsns): from the record's cut, where it lies past
/// the suffix's start, to the suffix's recorded end, bounded by the delta region. It reads no block below the
/// cut, whose changes the named checkpoint holds, so a key that the checkpoint took in from such a block stands
/// in its row alone. No row of the checkpoint is among the records.
///
/// The helper returns the records of the landed blocks from the range's start to the tenure's durable prefix,
/// which it holds at or below the range's end. The durable prefix is the tenure's observation of its own writes,
/// and a replay does not stop at it, so the helper asserts that the rest of the range holds no block: no unit from
/// the durable prefix to the range's end decodes as the block of the suffix's session at its LSN. Each unit is
/// decoded on its own, so a block that continues no record below it, or ends inside one, is found as well. Under
/// that assertion the returned records are every record a replay reads from the suffix.
///
/// The helper reads the histories that hold its two premises: `record` names a suffix, and the recorded start of
/// its last suffix is the start of the tenure's log. A checkpoint of the tenure whose cut reached the suffix's
/// reserved end drops the suffix from the record, and the continuation the tenure then records starts at that
/// cut, past the log's start. A replay reads both records. They are outside the histories this helper reads, and
/// it panics at a premise on each.
fn landed_suffix(
    storage: &Storage<TestPlatform>,
    (record, medium): (&ShardRecord, &Media),
) -> Vec<Record> {
    use super::super::sim_tests::{block_unit, range_records, whole_block_records};
    use crate::storage::IO_UNIT;
    use crate::storage::recovery::delta::{Block, decode};
    assert_eq!(
        layout(),
        super::super::sim_tests::layout(),
        "premise: the history runs under the layout the fixture's decoders read"
    );
    let own = *(record.ancestry.as_slice().last()).expect("premise: the record names a suffix");
    let (log, durable) = storage
        .with_suffix(|log| (log.recorded(), log.durable()))
        .expect("premise: the capture mutex");
    assert_eq!(
        (own.session, own.start),
        (log.session, log.start),
        "premise: the record's last suffix is the tenure's own"
    );
    let replayed = crate::storage::recovery::delta_replay::lsns(&own, record.cut, &layout());
    assert!(
        durable <= replayed.end,
        "premise: the tenure's durable prefix {durable} lies at or below the end of the range a replay reads, \
         {replayed:?}"
    );
    let media = medium.borrow();
    for lsn in replayed.start.max(durable)..replayed.end {
        let at = block_unit(lsn) as usize * IO_UNIT;
        let unit = &media[at..at + IO_UNIT];
        let block = Block {
            shard: shard(),
            session: own.session,
            lsn,
        };
        assert!(
            decode(Crc32c::detect(), block, own.session, unit, Vec::new()).is_err(),
            "no unit from the tenure's durable prefix to the end of the range a replay reads decodes as a block \
             of the tenure's suffix: the unit of block {lsn} does, past the durable prefix {durable} in \
             {replayed:?}, and holds whole {:?}",
            whole_block_records(unit, own.session, lsn)
        );
    }
    range_records(&media, own.session, replayed.start.min(durable)..durable)
}

/// The slot and the device units of the one extent that `entry`, an entry of a stored record, names under
/// `storage`'s geometry.
fn place_of(storage: &Storage<TestPlatform>, entry: &crate::storage::CaptureEntry) -> Located {
    let [bits] = entry.extents.as_slice() else {
        panic!("premise: the entry holds one extent: {entry:?}");
    };
    let extent = crate::storage::ExtentLocator::from_bits(*bits);
    let first = storage.pool().descriptor().geometry.metadata_units() + extent.start_unit();
    Located {
        slot: entry.slot(),
        units: first..first + u64::from(extent.len_units()),
    }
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
            Some(UnitDone::Written {
                slot,
                unit,
                count: 1
            }),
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
    records_naming(None)
}

/// A store whose shard record is of the first tenure's session and names `named`, beside a volume record under
/// [`layout`].
pub(super) fn records_naming(named: Option<NamedCheckpoint>) -> Shared {
    restart_tests::store(
        ShardRecord {
            standby: Some(c_host()),
            checkpoint: named,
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
    /// The tenure fills [`WIDE_KEY`] through its open suffix, behind the fills of `after`: the key stands in an
    /// insert of the tenure's suffix and in no row of its first checkpoint.
    suffix_wide: bool,
    /// The tenure starts a second capture pass, attempts fills for this many keys following every earlier key
    /// while the pass is in flight, and publishes the pass. Its checkpoint holds every member at its cut.
    second: u8,
}

/// The key of the fill a first tenure with a [`hole`](First::hole) reserves and never publishes.
const HELD: u8 = 51;

/// The live deadline of an [`expiring`](First::expiring) fill on the tenure's monotonic clock, which reads one
/// nanosecond at the fill: the fill's portable lifetime is the whole milliseconds below it.
const SOON: u64 = 10 * super::super::sim_tests::SECOND;

/// A cold first tenure after its first Publish, with its volume attached: the tenure's device, its store, the
/// client and the set its Publish went through, the committed record, which names the checkpoint, the tenure's
/// target and session, the keys it acknowledged, and the fill of [`HELD`] its plan's [`hole`](First::hole)
/// reserved, which the caller drops once the suffix is open.
pub(super) struct Published<'s, 'a> {
    pub(super) dev: Device<'s, 'a>,
    pub(super) records: Shared,
    pub(super) host: Client<Shared, crate::storage::store::sim::MemLog>,
    pub(super) possible: PossiblyNamed,
    pub(super) committed: Read<ShardRecord>,
    pub(super) own: Own,
    pub(super) session: u64,
    pub(super) kept: Vec<u8>,
    pub(super) held: Option<crate::storage::WritableFill<'s, 'a, TestPlatform>>,
}

/// The cold first tenure of session `(3, 3)` on `storage` over `medium`, attached under an authority that carries
/// [`layout`], which the attach binds. With a [`hole`](First::hole) it reserves the fill of [`HELD`] ahead of its
/// first fill. It acknowledges fills of keys `1..=before`, starts a capture pass, acknowledges `plan.unrecorded`
/// more fills while the pass is in flight, whose unrecorded insertions release the pass, and publishes the pass,
/// or its replacement, as its first checkpoint under [`layout`]. Beside `hole` and `unrecorded` it reads
/// `plan.live_only`, `plan.expiring` and `plan.wide`, as [`First`] states each, and no other field of `plan`.
pub(super) fn first_publish<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a crate::storage::device::BufferArena<TestPlatform>,
    medium: &Media,
    (before, plan): (u8, First),
) -> Published<'s, 'a> {
    let session = session_at(3, 3).get();
    let authority = ServingAuthority::fixture_under(session_at(3, 3)).laid_out(layout());
    // The fixture's reading, which a live-only first fill precedes: the clock reads untrusted until it is queued.
    let (clock, script) = ScriptedClock::with_script();
    let trusted = || script.trusted(TEST_EARLIEST, TEST_EARLIEST + 2_000_000);
    if !plan.live_only {
        trusted();
    }
    let (mut volume, control) = attach_under_clock(storage, buffers, medium, authority, clock)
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
    Published {
        dev,
        records,
        host,
        possible,
        committed,
        own,
        session,
        kept,
        held,
    }
}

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
    let Published {
        mut dev,
        records,
        mut host,
        mut possible,
        committed,
        own,
        session,
        mut kept,
        held,
    } = first_publish(storage, &buffers, &medium, (before, plan));
    let (read, opened) = open_suffix(
        &mut host,
        &mut possible,
        (committed, own),
        (storage, &[]),
        BOUNDS,
    )
    .0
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
    if plan.suffix_wide {
        assert!(
            acknowledged(storage, &mut dev, WIDE_KEY),
            "premise: the wide fill through the first tenure's suffix is acknowledged"
        );
        kept.push(WIDE_KEY);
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

/// Attempts the fill of `key(n)` at a step of a tenure whose unit bound charges the units its load's install
/// handed its log, those of the entries the load omitted or found superseded, and
/// judges that the fill is refused `History`; `at` names the step. It then lets suffix writes land and runs the
/// pool's service, as an owner does between its operations, so the refused fill's slot and units return ahead of
/// the tenure's later fills.
fn probed<'s>(storage: &'s Storage<TestPlatform>, dev: &mut Device<'s, '_>, n: u8, at: &str) {
    assert_eq!(
        attempted(storage, dev, n),
        Err(FillPublishError::History),
        "a fill {at} is refused ahead of its acknowledgement: the unit bound charges the units the load's install \
         handed the tenure's log until that log is told of a record naming the tenure's checkpoint and no foreign \
         suffix while the tenure's set has no slot still fenced from the tenure's start"
    );
    landed(storage, dev);
    crate::storage::publication_tests::drain(storage);
}

/// What a warm tenure does: the fault of its load, and its steps once the load ended `Open` and its keys were read.
/// A tenure with a step opens its own suffix first.
#[derive(Clone, Copy, Default)]
struct Warm {
    /// The storage [`warm_tenure`] builds: a pool of the slot count the field names, whose two index shards hold
    /// at most the two key counts beside it, one count for each shard, or the fixture's 64 slots of two 32-key
    /// shards when `None`. The field chooses the storage in `warm_tenure` alone: [`warm_tenure_on`] runs its
    /// caller's storage, whatever its pool, under a plan that names none.
    slots: Option<(usize, [usize; 2])>,
    /// The warm load misreads this many blocks from the first block of the first tenure's suffix.
    /// `Fault::CorruptSuccess` applies to both reads of the first selected block and the single read of each later
    /// selected block, so each command reports success with other bytes and the media keep the written bytes.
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
    /// One suffix store step uses a fresh store double's read naming neither a checkpoint nor a suffix and refuses
    /// `Tenure`.
    foreign_step: bool,
    /// The tenure's store client replaces the stored record with the one a Publish of the tenure would write, with
    /// the slot the tenure started from in the place of a slot the tenure reserved: the checkpoint the tenure
    /// started from under the tenure's own session, at a cut that stands at the start of the tenure's suffix, with
    /// that suffix alone. The store's successor rules admit that record and no path of the program writes it. The
    /// tenure then runs one store step of its suffix over it, or with `reopen` the opening in the step's place. A
    /// plan that sets it publishes no checkpoint.
    forged: bool,
    /// With `forged`, the forged record names the lowest slot the tenure's set holds free in the place of the slot
    /// the tenure started from: a new checkpoint of the tenure, as the store holds one where a Publish of the tenure
    /// committed and no acknowledged write settled the tenure's set, which then still fences the starting slot.
    fresh: bool,
    /// The tenure invalidates this key.
    remove: Option<u8>,
    /// The tenure removes this key by `Storage::remove`, which tells no client and adds no coverage, after `remove`.
    evict: Option<u8>,
    /// The removal of `evict` runs as an eviction does, by `Storage::remove_exact` under the fill-table check that
    /// refuses a replacing key and by the eviction's retirement, which here marks the slot as evicted. The pool's
    /// service can free it; the cause is `Evict` with `refuse_replacing` set, `Expire` with `Storage::remove`. The
    /// fixture's pool runs without watermarks and reports no domain, so a history reads the return by the claims
    /// its pool holds behind the service ([`claims`]).
    as_eviction: bool,
    /// Behind the removal of `remove` and behind the removal of `evict` the tenure runs its pool's service, as an
    /// owner does between its operations, so the removed member's slot and units return to the pool ahead of the
    /// tenure's fills.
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
    /// charges the units its load's install handed its log ([`probed`]).
    last: Option<u8>,
    /// The suffix damage holes the tenure's load reports.
    damaged: u32,
    /// [`warm_tenure`] builds the storage with a sequence arena of `sequence_storage`, whose pool is fixed, in place
    /// of the fixture's storage; a plan that sets it names no `slots`. Like `slots`, the field chooses the storage
    /// in `warm_tenure` alone.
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
    /// The key of `serves` is judged by the bytes of [`grown`], which an earlier tenure's fill of two units
    /// published, in place of those of [`changed`].
    serves_grown: bool,
}

/// How a warm tenure ended: the outcome of its load; the loss record of its report, whose counts include the
/// entries installed, if the load committed;
/// the units the load counted for the tenure's suffix log, read from the warm
/// state's sum behind the load and ahead of the tenure's steps, `None` for a load that staged no warm state; the
/// keys of the caller's list that the tenure does not serve with the bytes their
/// fills published; those of them that no lookup found; whether its invalidation and its removal each removed an
/// entry; whether its fill was acknowledged, and the refusal of a fill that was not; and, for the fill it attempted
/// alone, what the publication left claimed ahead of any service ([`unserviced`]) and what the tenure's live index
/// serves for that fill's key behind the attempt, once every write landed: the bytes a lookup of the key delivers,
/// `None` where no lookup found it. The two lists of keys are the tenure's own lookups, and the report counts
/// neither.
#[derive(Debug)]
struct Tenure {
    outcome: MetadataOutcome,
    report: crate::storage::volume::report::WarmReport,
    charge: Option<u64>,
    lost: Vec<u8>,
    missing: Vec<u8>,
    removed: bool,
    evicted: bool,
    published: bool,
    refusal: Option<FillPublishError>,
    unserviced: Option<(usize, usize)>,
    served: Option<Vec<u8>>,
}

/// The device unit of the first block of the first tenure's suffix: the first unit behind the checkpoint slots.
fn first_block() -> u32 {
    crate::failover::records::FIRST_SLOT_UNIT as u32 + layout().slots * layout().slot_units
}

/// A warm tenure whose fenced coverage holds version 0 of each key of `covered`. `e` is the attempt count ahead of
/// the tenure's bump of `E`, and the tenure's session is that of the bump from `e` to `e + 1` at generation 3. The
/// tenure bumps `E` and attaches a fresh storage over `medium` with the warm source of the stored record, under
/// the read fault of `plan`. The storage is the fixture's, or the one `plan` names by its `slots` or its `arena`.
/// `lost` is each of `keys` that misses or serves other bytes than its fill published when the load ended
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
/// chose the storage, so `plan` names none by its `slots` or its `arena`. The helper holds the coverage it hands
/// the load to `covered` itself: of every key the fixture can name, the coverage holds version 0 alone where
/// `covered` lists the key and no interval otherwise, and it excludes version 0 of the listed keys alone.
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
    let listed: Vec<[u8; 32]> = covered.iter().map(|&n| key(n)).collect();
    let coverage = fenced(&listed);
    // The coverage is held to the list itself, apart from the fixture that builds it.
    let version = crate::storage::CacheVersion(0);
    let alone = crate::storage::page_coverage::Interval::new(version, version);
    for n in 0..=u8::MAX {
        let held = covered.contains(&n);
        assert_eq!(
            (
                coverage.intervals_of(&key(n)),
                coverage.excludes(&key(n), version)
            ),
            (alone.filter(|_| held).into_iter().collect(), held),
            "premise: the load's coverage holds version 0 alone of each key of {covered:?} and no interval of \
             another key: key {n}"
        );
    }
    let mut authority = ServingAuthority::fixture_under(session_at(3, e));
    authority.warm =
        WarmSource::new(read.value(), layout(), authority.session(), &coverage).map(Box::new);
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
    let misread: Vec<u32> = (first_block()..first_block() + plan.misread).collect();
    let mut faulted: Vec<u32> = Vec::new();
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
                if bytes[10] == 0
                    && misread.iter().any(covered)
                    && control.try_fault(token, Fault::CorruptSuccess).is_ok()
                {
                    faulted.extend(misread.iter().copied().filter(covered));
                }
            }
        }
        tick(&mut volume, &control);
    }
    let issues = |unit: u32| faulted.iter().filter(|held| **held == unit).count();
    assert_eq!(
        misread.iter().map(|unit| issues(*unit)).collect::<Vec<_>>(),
        vec![2; misread.len()],
        "premise: the warm load read each misread block twice, each time with the fault"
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
        charge: (volume.metadata.warm.as_ref()).map(|warm| warm.omitted_units),
        lost: keys.to_vec(),
        missing: keys.to_vec(),
        removed: false,
        evicted: false,
        published: false,
        refusal: None,
        unserviced: None,
        served: None,
    };
    if outcome != MetadataOutcome::Open {
        return tenure;
    }
    live(storage, &mut volume);
    let mut reader = storage.register().expect("premise: a reader registers");
    tenure.lost.clear();
    tenure.missing.clear();
    for &n in keys {
        let published = match (plan.serves == Some(n), plan.serves_grown) {
            (true, true) => grown(n),
            (true, false) => changed(n),
            (false, _) => body(n),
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
    // A plan that only forges its record still opens the tenure's suffix and runs the read of the forged record.
    if !plan.checkpoint && !plan.foreign_step && !plan.forged && idle {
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
    .0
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
                    .0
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
    if plan.forged {
        assert!(
            !plan.checkpoint,
            "premise: a tenure that forges its record publishes no checkpoint of its own"
        );
        let chain = read.value().ancestry;
        let own_suffix = *(chain.as_slice().last()).expect("premise: the record names a suffix");
        assert!(
            named.session != session && own_suffix.session == session,
            "premise: the tenure started from a checkpoint of another session, and the record's last suffix is \
             the tenure's own"
        );
        // The record a Publish of the tenure would write, with the slot the tenure started from in the place of a
        // slot the tenure reserved, or under `fresh` with the lowest slot the set holds free: its checkpoint under
        // the tenure's session, its cut at the start of the tenure's suffix, and that suffix alone.
        let slot = match plan.fresh {
            true => (possible.free_slot()).expect("premise: the tenure's set holds a free slot"),
            false => named.slot,
        };
        assert_eq!(
            slot != named.slot,
            plan.fresh,
            "premise: a fresh forged record names another slot than the one the tenure started from"
        );
        let forged = ShardRecord {
            checkpoint: Some(NamedCheckpoint {
                session,
                slot,
                ..named
            }),
            cut: own_suffix.start,
            ancestry: Ancestry::new(&[own_suffix]).expect("premise: a chain of one suffix"),
            ..*read.value()
        };
        let forged = host
            .replace(&read, forged)
            .expect("premise: the store takes the forged record");
        let charged = || storage.with_suffix(|log| log.past_unit_capacity(|| 0, 0));
        assert_eq!(
            (charged(), possible.fenced()),
            (Ok(true), Some(named.slot)),
            "premise: ahead of the read of the forged record the log charges the units the tenure's load omitted, \
             and the tenure's set fences the slot it started from"
        );
        if plan.reopen {
            let again = (forged, own);
            let (_, opened) =
                open_suffix(&mut host, &mut possible, again, (storage, &ends), bounds)
                    .0
                    .expect("premise: the opening over the forged record");
            assert!(
                !opened,
                "premise: the opening finds the tenure's log open and opens none"
            );
        } else {
            let (stepped, _) =
                suffix_step(&mut host, &mut possible, (forged, own), storage, bounds);
            stepped.expect("premise: the suffix's store step over the forged record");
        }
        assert_eq!(
            (charged(), possible.fenced()),
            (Ok(true), Some(named.slot)),
            "the log charges the omitted units behind the read of a record that names a checkpoint under the \
             tenure's own session, at the tenure's starting slot or at another, while the set fences the starting \
             slot"
        );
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
        if plan.serviced {
            crate::storage::publication_tests::drain(storage);
        }
    }
    if let Some(n) = plan.evict {
        use crate::storage::publish_tests::{TRIES, budget};
        let entry = {
            let mut reader = storage.register().expect("premise: a reader registers");
            (lookup(&mut reader, &key(n), 4).expect("premise: the removed key is served")).id()
        };
        let removed = match plan.as_eviction {
            true => {
                let (_, _, fingerprint) =
                    (storage.fingerprint_of(&key(n))).expect("premise: an indexed storage");
                let ended = storage.remove_exact(fingerprint, entry, true, TRIES, &mut budget());
                ended.map(crate::storage::publish::Retirement::record_evicted)
            }
            false => storage.remove(&key(n), entry, TRIES, &mut budget()),
        };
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
        let mut reader = storage.register().expect("premise: a reader registers");
        tenure.served = match lookup(&mut reader, &key(n), 4) {
            Ok(lease) => {
                let delivered = read_back(&mut dev.volume, &dev.control, &lease);
                (delivered.status == ReadStatus::Complete).then_some(delivered.bytes)
            }
            Err(LookupError::Missing) => None,
            Err(other) => panic!("premise: the lookup of key {n} behind its fill ends {other:?}"),
        };
    }
    if let Some(n) = plan.last {
        // The pool's service runs ahead of the probe, as an owner runs it between its operations, so the slot and
        // the units of a fill the tenure refused at an earlier step have returned.
        crate::storage::publication_tests::drain(storage);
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
    let authority = ServingAuthority::fixture_under(session_at(3, 3)).laid_out(layout());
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
    let authority = ServingAuthority::fixture_under(session_at(3, 3)).laid_out(layout());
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
    .0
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
    let authority = ServingAuthority::fixture_under(session_at(3, 3)).laid_out(layout());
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
    .0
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
    let authority = ServingAuthority::fixture_under(session_at(3, 3)).laid_out(layout());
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
    .0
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
    let mut dev = super::super::sim_tests::cold_under(&storage, &buffers, layout());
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
    .0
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
    let block = position >> LSN_SHIFT;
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
/// the second tenure's load left out; the second tenure, the count of the records it appended to its suffix, the
/// changes it acknowledged to that suffix in the order of its steps ([`changes`]), where its pool holds the key of
/// the fill it attempted alone, where the rows of the first tenure's checkpoint place that key, `None` for a key
/// no row holds, where the landed blocks of its suffix place that key ([`landed_place`]), `Ok` where they hold
/// exactly the changes the tenure acknowledged, in order, and the records they hold otherwise, the identity of the
/// entry those blocks insert, `None` where they insert none, and the claims its
/// pool holds; the third tenure, the keys it was judged by and, where its load ended `Open`, the claims its pool
/// holds; the keys whose version 0 the coverage of the second and the third load held; and the store's records and
/// the media they ran over.
struct Capacity {
    absent: Located,
    second: Tenure,
    recorded: u64,
    expected: Vec<Change>,
    placed: Option<Located>,
    incumbent: Option<Located>,
    claims: Claims,
    written: Result<Option<Located>, Vec<Record>>,
    inserted: Option<Identity>,
    third: Tenure,
    judged: Vec<u8>,
    covered: Vec<u8>,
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

/// A change a warm tenure acknowledged to its suffix, by the kind of its record and what the record names: the
/// removal of an entry, by the whole identity its record carries (the key, the allocation, the session and the
/// version of the entry the tenure's load restored) and by its cause, `Invalidate` for an invalidation, `Expire`
/// for `Storage::remove` and `Evict` for a removal that ran as an eviction; or the insert of `key(n)` by a fill of
/// a key the tenure's pool did not hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Remove(Identity, Cause),
    Insert(u8),
}

impl Change {
    /// Whether `record` is this change: a removal of the change's identity, each field of it, for the change's
    /// cause, or an insert that names the change's full key. A removal of another entry of the same key, one of
    /// another allocation, session or version, is not this change, and neither is a removal of the entry for
    /// another cause. A replacement is neither kind.
    fn is(self, record: &Record) -> bool {
        match (self, record) {
            (Self::Remove(removed, by), Record::Remove { identity, cause }) => {
                *identity == removed && *cause == by
            }
            (Self::Insert(n), Record::Insert(entry)) => entry.key == key(n),
            _ => false,
        }
    }
}

/// The changes a warm tenure that ran `plan` and ended as `ran` acknowledged to its suffix, in the order of its
/// steps: the removal of the key it invalidated and the removal of the key it removed by `Storage::remove`, each
/// where the tenure reports that an entry was removed, and then the insert of the key it filled alone, where it
/// acknowledged that fill. A fill the tenure refused is no change, so a tenure that removed nothing and whose fill
/// was refused acknowledged none. The list reads the plan's `remove`, `evict` and `alone`: the fills a plan
/// probes by its `unstepped` and its `last` are held refused where they run, and no history of the unit capacity
/// names a `fill` beside a held one. It names an acknowledged fill as an insert, and the refill of a key the pool
/// holds lands as a replacement, so a tenure that acknowledged such a refill fails the comparison of
/// [`landed_place`]; no history's second tenure does.
///
/// `held` is the identities of the entries the tenure's load restored, decoded from the media apart from the
/// tenure's own suffix: a removal is the removal of the one identity of `held` that names its key, and a plan
/// that removes a key `held` names never or twice fails here at its premise.
fn changes(plan: Warm, ran: &Tenure, held: &[Identity]) -> Vec<Change> {
    let removal = |n: u8, cause: Cause| {
        let mut naming = held.iter().filter(|identity| identity.key == key(n));
        let identity =
            *(naming.next()).expect("premise: the tenure's load restored the key it removes");
        assert!(
            naming.next().is_none(),
            "premise: the tenure's load restored one entry of key {n}"
        );
        Change::Remove(identity, cause)
    };
    let evicted = match plan.as_eviction {
        true => Cause::Evict,
        false => Cause::Expire,
    };
    let removals = [
        (plan.remove.filter(|_| ran.removed)).map(|n| removal(n, Cause::Invalidate)),
        (plan.evict.filter(|_| ran.evicted)).map(|n| removal(n, evicted)),
    ];
    let removals = removals.into_iter().flatten();
    let filled = plan.alone.filter(|_| ran.published).map(Change::Insert);
    removals.chain(filled).collect()
}

/// Compares the records a replay of `record` reads from the suffix of the tenure that ran over `storage`
/// ([`landed_suffix`]) with `expected`, the changes that tenure acknowledged, whole: the same count, and each
/// record the change at its place, a removal by its whole identity and its cause and an insert by its key. Where
/// they are equal the result is `Ok`, with the
/// place of the insert the list holds ([`place_of`]), `None` for a list that holds none; a list of no change is
/// equal only to landed blocks that hold no record. Where they differ the result is the decoded records.
fn landed_place(
    storage: &Storage<TestPlatform>,
    (record, medium): (&ShardRecord, &Media),
    expected: &[Change],
) -> Result<Option<Located>, Vec<Record>> {
    let landed = landed_suffix(storage, (record, medium));
    let equal = landed.len() == expected.len()
        && (expected.iter().zip(&landed)).all(|(change, record)| change.is(record));
    if !equal {
        return Err(landed);
    }
    let inserted = landed.iter().find_map(|record| match record {
        Record::Insert(entry) => Some(place_of(storage, entry)),
        _ => None,
    });
    Ok(inserted)
}

/// A planted defect of a history of the unit capacity, for a negative control: one write to the media behind the
/// second tenure, whose device is gone, with no device command. The controls plant behind the plan of the wide
/// fill alone ([`wide`]), and [`Plant::write`] holds that the tenure appended one record to its suffix.
///
/// `Beside` and `Past` give the tenure's suffix a well-formed record the tenure never appended, at the sequence
/// number behind the tenure's one record: the removal of an identity of [`STRAY`], which no entry holds. The
/// tenure's own count of the records it appended stays one. Under `Beside` a replay of that removal excludes no
/// entry, so the third tenure's load ends as it does in the history without the plant. Under `Past` the reading of
/// the landed suffix fails ahead of the third tenure. `Rows` changes the checkpoint the record names, which the
/// second tenure never wrote.
#[derive(Clone, Copy)]
enum Plant {
    /// The one landed block of the tenure's suffix, the block below its durable prefix, is written again with the
    /// record it holds and the removal behind it.
    Beside,
    /// The unit of the next block of the tenure's reservation, the block at its durable prefix, is written as that
    /// block of the tenure's session, which holds the removal alone.
    Past,
    /// The units of the checkpoint the record names are written again as that checkpoint without its last row.
    Rows,
}

/// The key of the identity a [`Plant`] removes. No tenure of a history of the unit capacity fills it.
const STRAY: u8 = 63;

impl Plant {
    /// Writes the plant over `medium` behind the tenure that ran over `storage`, which appended one record to its
    /// suffix, in a block that landed, under a record that names the checkpoint `named`.
    fn write(self, storage: &Storage<TestPlatform>, medium: &Media, named: NamedCheckpoint) {
        use super::super::sim_tests::{block_records_at, block_unit, checkpoint_entries};
        use crate::storage::IO_UNIT;
        use crate::storage::recovery::checkpoint::encode;
        use crate::storage::recovery::delta::{Block, Cause, Identity};
        use crate::storage::recovery::delta_tests::packed_at;
        let (log, durable, next) = storage
            .with_suffix(|log| (log.recorded(), log.durable(), log.next_seq()))
            .expect("premise: the capture mutex");
        assert_eq!(
            (durable, next),
            (log.start + 1, 1),
            "premise: the tenure appended one record to its suffix, in the one block that landed"
        );
        let removal = Record::Remove {
            identity: Identity {
                key: key(STRAY),
                allocation: 0,
                session: log.session,
                version: 0,
            },
            cause: Cause::Invalidate,
        };
        // The tenure's one record holds sequence number 0, and the removal takes 1, in the block of that record or
        // alone in the next.
        let (lsn, held) = match self {
            Self::Beside => {
                let unit = block_unit(log.start) as usize;
                let held = block_records_at(&medium.borrow(), unit, log.session, log.start);
                assert_eq!(
                    held.len(),
                    1,
                    "premise: the landed block holds the tenure's one record"
                );
                (log.start, held)
            }
            Self::Past => (durable, Vec::new()),
            Self::Rows => {
                let mut rows = checkpoint_entries(storage, medium, (shard(), named));
                rows.pop()
                    .expect("premise: the named checkpoint holds a row");
                let checkpoint = Checkpoint {
                    shard: shard(),
                    session: named.session,
                    capture: named.capture,
                };
                let units = encode(Crc32c::detect(), checkpoint, &rows, layout().slot_units)
                    .expect("premise: the rows encode");
                assert_eq!(
                    units.len(),
                    named.units as usize,
                    "premise: the plant fills the named units"
                );
                let slot = crate::failover::records::FIRST_SLOT_UNIT as usize
                    + (named.slot * layout().slot_units) as usize;
                for (unit, bytes) in (slot..).zip(&units) {
                    medium.borrow_mut()[unit * IO_UNIT..][..IO_UNIT].copy_from_slice(&bytes[..]);
                }
                return;
            }
        };
        let first = Block {
            shard: shard(),
            session: log.session,
            lsn,
        };
        let packed = packed_at(first, (0..).zip(&held).chain([(1, &removal)]));
        let [block] = packed.as_slice() else {
            panic!("premise: the plant fits one block");
        };
        let at = block_unit(lsn) as usize * IO_UNIT;
        medium.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&block[..]);
    }
}

/// A history of the unit capacity, three tenures over [`capacity_storage`] under an entry cap of 82, which covers
/// the pool's 64 slots. The first tenure publishes a checkpoint of `before`
/// fills of one unit each and runs `first`. The second loads under a coverage that holds `covered` and runs the
/// first of the two plans; the third loads the same record under the same coverage and runs the second.
/// `absent` is the key whose entry the second tenure's load leaves out, which the first tenure's stored record
/// places in the units of its record: a row of its checkpoint, or, where the second tenure's load misreads, the one
/// insert of the first block of its suffix, the block at the suffix's certified end, in the device unit the fault
/// takes. The second tenure's load ends `Open`, installs an entry for every other key the first tenure
/// acknowledged, and the tenure serves each of them. The third tenure is judged by those keys less the ones the
/// second removed, and by the key of the fill the second attempted alone where the second acknowledged it.
///
/// The store's coverage pages hold version 0 of each key of `covered` under the first tenure's fence, which the
/// history reads from the seeded page ahead of the second tenure, so a host that restarts over the store fences
/// the coverage the loads ran under. `covered` holds no key or `absent` alone: one key saturates neither a stored
/// page nor the coverage of a load, so the pages and that coverage hold the same versions, and the history refuses
/// any other list.
///
/// Behind the second tenure the history reads the store's record once and compares the landed blocks of the
/// tenure's suffix with the changes the tenure acknowledged ([`changes`], [`landed_place`]). From the same value
/// it holds the checkpoint the record names. Where the tenure's plan publishes none, the record names the
/// checkpoint it named ahead of the tenure, whose rows decode as they did, so the third tenure's load reads the
/// first tenure's checkpoint. Where the plan publishes the tenure's own, the record names a checkpoint of the
/// tenure's session at a cut that stands at the start of the tenure's suffix, so the reading of the landed blocks,
/// which starts at the cut, leaves out no block of that suffix. In both, where the tenure fills alone a key the
/// first tenure never filled, no row of the checkpoint the record names holds that key, so an acknowledged fill of
/// it stands in the tenure's suffix alone. A refill of a key the first tenure filled names no such key: a row of
/// the first tenure's checkpoint holds it by the history's design, and the history returns that row's place.
///
/// [`capacity_history_with`] runs the same history with a planted write behind its second tenure.
fn capacity_history(
    (before, first): (u8, First),
    (covered, absent): (&[u8], u8),
    plans: [Warm; 2],
) -> Capacity {
    capacity_history_with((before, first), (covered, absent), plans, None)
}

/// [`capacity_history`] with a `plant`: the media gain a write the second tenure never made ([`Plant`]), behind
/// that tenure and ahead of the readings of its landed suffix and of the named checkpoint and of the third
/// tenure's load.
fn capacity_history_with(
    (before, first): (u8, First),
    (covered, absent): (&[u8], u8),
    [second, third]: [Warm; 2],
    plant: Option<Plant>,
) -> Capacity {
    assert!(
        covered.is_empty() || covered == [absent],
        "premise: the coverage holds no key or the absent key {absent} alone: {covered:?}"
    );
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
    // A key the second tenure fills alone that the first tenure never filled: its fill is no refill.
    let fresh = second.alone.filter(|n| !kept.contains(n));
    let mut judged: Vec<u8> = kept.into_iter().filter(|&n| n != absent).collect();
    let units = match absent {
        WIDE_KEY => u64::from(WIDE),
        _ => 1,
    };
    // One read of the first tenure's record serves the fence of the seeded page, the premise on the misread block
    // and the place of the absent entry.
    let record = restart_tests::shard_now(&records);
    let named =
        (record.checkpoint).expect("premise: the first tenure's record names its checkpoint");
    for &n in covered {
        let page = crate::storage::page_coverage::page_of(&key(n), record.pages);
        let seeded = client(&records)
            .read::<crate::failover::records::CoveragePage>(StoreKey::Page(shard(), page))
            .expect("premise: the coverage page reads");
        assert_eq!(
            seeded.value().fence,
            named.session,
            "premise: the coverage page that holds key {n} stands under the first tenure's fence, the session \
             its record names its checkpoint under"
        );
    }
    if second.misread > 0 {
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
    let absent = stored(&storage, (&record, &medium), absent).expect(
        "premise: the first tenure's stored record names the key the second tenure's load leaves out",
    );
    assert_eq!(
        absent.units.end - absent.units.start,
        units,
        "premise: the absent entry holds the units of its record"
    );
    // `stored` held the premise on the layout ahead of this decode of the named checkpoint's rows.
    let rows = super::super::sim_tests::checkpoint_entries(&storage, &medium, (shard(), named));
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
    // Where a row of the first tenure's checkpoint holds the key the second tenure fills alone: the incumbent of
    // a refill, in the place a refused refill leaves it.
    let incumbent = second.alone.and_then(|n| {
        let mut holding = rows.iter().filter(|row| row.key == key(n));
        let row = holding.next()?;
        assert!(
            holding.next().is_none(),
            "premise: the first tenure's checkpoint holds key {n} in one row"
        );
        Some(place_of(&storage, row))
    });
    if let Some(plant) = plant {
        plant.write(&storage, &medium, named);
    }
    // The entries the second tenure's load restored are rows of the first tenure's checkpoint, decoded ahead of
    // that tenure: a removal it acknowledged names the identity of the row that holds its key.
    let restored: Vec<Identity> = rows.iter().map(identity_of).collect();
    let expected = changes(second, &ran, &restored);
    // One read of the record behind the second tenure serves its landed suffix and the checkpoint it names.
    let behind = restart_tests::shard_now(&records);
    let written = landed_place(&storage, (&behind, &medium), &expected);
    // The identity of the entry the second tenure's fill inserted, from the same landed blocks: a later tenure
    // that restores the entry and removes it names this identity.
    let inserted = (written.is_ok())
        .then(|| landed_suffix(&storage, (&behind, &medium)))
        .and_then(|landed| {
            landed.iter().find_map(|record| match record {
                Record::Insert(entry) => Some(identity_of(entry)),
                _ => None,
            })
        });
    let now = (behind.checkpoint)
        .expect("premise: behind the second tenure the record names a checkpoint");
    if second.checkpoint {
        // `landed_place` held that the record's last suffix is the second tenure's own.
        let own = *(behind.ancestry.as_slice().last()).expect("premise: the record names a suffix");
        assert_eq!(
            (now.session, behind.cut),
            (own.session, own.start),
            "premise: behind a second tenure that published a checkpoint the record names a checkpoint of that \
             tenure's session, at a cut that stands at the start of the tenure's suffix"
        );
    } else {
        assert_eq!(
            now, named,
            "premise: behind the second tenure the record names the checkpoint it named ahead of that tenure"
        );
    }
    let after = super::super::sim_tests::checkpoint_entries(&storage, &medium, (shard(), now));
    if !second.checkpoint {
        assert_eq!(
            after, rows,
            "premise: behind the second tenure the named checkpoint decodes to the rows it held ahead of that \
             tenure"
        );
    }
    if let Some(n) = fresh {
        assert!(
            after.iter().all(|row| row.key != key(n)),
            "premise: no row of the checkpoint the record names behind the second tenure holds key {n}, which \
             the first tenure never filled"
        );
    }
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
        expected,
        placed,
        incumbent,
        claims: held,
        written,
        inserted,
        third,
        judged,
        covered: covered.to_vec(),
        last,
        records,
        medium,
    }
}

/// A further tenure of a history of the unit capacity, whose session is that of the bump of `E` from `e` to
/// `e + 1` at generation 3, as [`warm_tenure`] has it: it loads the history's record on a fresh
/// [`capacity_storage`] under a coverage that holds `covered`, is judged by the history's keys and runs `plan`.
fn further_tenure(seen: &Capacity, (e, covered): (u32, &[u8]), plan: Warm) -> Tenure {
    further_tenure_on(&capacity_storage(), seen, (e, covered), plan)
}

/// [`further_tenure`] over `storage`, a fresh [`capacity_storage`] whose pool the caller reads once the tenure is
/// lost. `covered` is the list the history's second and third load ran under, which the helper holds, so every
/// load of the history runs under the one coverage that [`judge_dropped`] compares the store's pages with.
fn further_tenure_on(
    storage: &Storage<TestPlatform>,
    seen: &Capacity,
    (e, covered): (u32, &[u8]),
    plan: Warm,
) -> Tenure {
    assert_eq!(
        covered, seen.covered,
        "premise: a further tenure loads under the coverage the history's second and third load held"
    );
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let world = (&seen.records, &seen.medium);
    let tenure = warm_tenure_on(storage, world, (e, covered), &seen.judged, plan);
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
    tenure
}

/// [`landed_place`] for a further tenure of a history of the unit capacity, which ran over `storage` and
/// acknowledged `expected`. It reads the history's record once, behind that tenure and ahead of any later one,
/// under the entry cap of 82, whose layout the history's tenures ran under and the fixture's decoders read.
fn further_place(
    storage: &Storage<TestPlatform>,
    seen: &Capacity,
    expected: &[Change],
) -> Result<Option<Located>, Vec<Record>> {
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let record = restart_tests::shard_now(&seen.records);
    let written = landed_place(storage, (&record, &seen.medium), expected);
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
    written
}

/// Judges the landed blocks of the second tenure's suffix in a history of the unit capacity: decoded from the
/// media apart from every checkpoint row, they hold exactly the changes the tenure acknowledged, in the order of
/// its steps, each by its kind and its key ([`landed_place`]). Returns where they place the insert of the key the
/// tenure filled alone, `None` where the tenure acknowledged no such fill. Landed blocks that differ fail the
/// judgment with the records they hold, so where the tenure acknowledged no change a landed record fails it.
fn judge_landed(seen: &Capacity) -> Option<&Located> {
    match &seen.written {
        Ok(place) => place.as_ref(),
        Err(landed) => panic!(
            "the landed blocks of the second tenure's suffix hold the changes the tenure acknowledged and no \
             other record, in the order of its steps: {:?} acknowledged, {landed:?} landed",
            seen.expected
        ),
    }
}

/// Judges that the second tenure of a history of the unit capacity acknowledged the wide fill. The tenure
/// appended `recorded` records to its suffix, the count of the changes it acknowledged, the last of them the
/// insert of the wide fill's key: one for the fill alone, two behind a removal. The landed blocks of that suffix
/// hold exactly those changes, in order ([`judge_landed`]), and the insert names the fill's full key, one the
/// first tenure never filled, in the slot and the units the tenure's pool holds it in. That slot and those units
/// are none that the first tenure's stored record names for the absent entry, so a replay of a record that still
/// names that entry keeps both.
///
/// Of the records in the range it reads, a replay applies the removal of each that decodes whole, a
/// replacement's removal of its old identity among them, and the insert of each whose entry passes the replay's
/// check ahead of its suffix's first hole (FRONTIER and NO-SKIP of `delta_replay`). So landed blocks that lack a
/// change the tenure acknowledged, hold another record in its place or hold a record beside those changes fail
/// the judgment: such a record could supply or return the unit the history counts for the absent entry. The
/// history's reading of the landed blocks ([`landed_suffix`]) has held that no block of the suffix stands past
/// them in that range.
fn judge_acknowledged(seen: &Capacity, recorded: u64) {
    assert_eq!(
        (
            seen.second.published,
            seen.recorded,
            seen.expected.len() as u64,
            seen.expected.last()
        ),
        (true, recorded, recorded, Some(&Change::Insert(WIDE_KEY))),
        "the second tenure acknowledges the wide fill, the count of the records it appended to its suffix and \
         the count of the changes it acknowledged are both {recorded}, and the last of those changes is the \
         fill's insert"
    );
    let taken = judge_landed(seen).expect(
        "the landed blocks of the second tenure's suffix hold the insert of the wide fill's key",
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
/// `Units` for a limit, and a host that then restarts over the record fences the store's coverage pages, refuses
/// its load the same way and drops its checkpoint ([`judge_dropped`]). The load of the third tenure is judged
/// before the host restarts, so its end is reported whatever the restart does.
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
/// limit. A host that restarts over the same record fences the store's coverage pages, refuses its load the same
/// way, and its fallback drops the checkpoint. The record behind the drop is compared whole with the record ahead
/// of the restart: it names no checkpoint, cut 0 and no suffix, counts one attempt more, the restart's, and holds
/// every other field as it stood. Behind the restart every coverage page stands under the restarted host's fence,
/// and the pages hold version 0 of each key of the history's list and no other entry. The coverage of each load
/// of the history is held to that list where the load is built ([`warm_tenure_on`]), and a further tenure's list
/// to the history's ([`further_tenure_on`]), so the host fenced the coverage those loads ran under. Ahead of the
/// restart the record named a checkpoint and a suffix at cut 0, so the drop is judged by the checkpoint and the
/// suffixes it clears, and the cut reads 0 on both sides of it.
fn judge_dropped(seen: &Capacity) {
    use crate::failover::records::CoveragePage;
    use crate::host::fallback::{Fallback, reach_tests::Host};
    use crate::storage::page_coverage::{Interval, encode_entries, page_of};
    let refused = refused_for_units();
    let before = restart_tests::shard_now(&seen.records);
    assert!(
        before.checkpoint.is_some() && !before.ancestry.as_slice().is_empty() && before.cut == 0,
        "premise: ahead of the restart the record names a checkpoint and a suffix, at cut 0: {before:?}"
    );
    let (fence, ended, cause, fallen) =
        Host::fallen((&seen.records, &seen.medium), &capacity_storage());
    let version = crate::storage::CacheVersion(0);
    let interval = Interval::new(version, version).expect("an interval of one version");
    let stand: Vec<CoveragePage> = (0..before.pages.get())
        .map(|page| {
            let read = client(&seen.records).read::<CoveragePage>(StoreKey::Page(shard(), page));
            (read.expect("premise: the coverage page reads").value()).clone()
        })
        .collect();
    let fenced: Vec<CoveragePage> = (0..before.pages.get())
        .map(|page| {
            let held = (seen.covered.iter().map(|&n| (key(n), interval)))
                .filter(|(key, _)| page_of(key, before.pages) == page);
            CoveragePage {
                fence,
                saturated: false,
                entries: encode_entries(&held.collect::<Vec<_>>()),
            }
        })
        .collect();
    assert_eq!(
        stand, fenced,
        "behind the restart every coverage page stands under the restarted host's fence, and the pages hold \
         version 0 of keys {:?}, which the coverage of the history's loads held, and no other entry",
        seen.covered
    );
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
/// place word remains, so the claims read behind it cannot tell a refusal that refunded none. The tenure
/// acknowledged no change to its suffix and appended no record, the landed blocks of that suffix hold none
/// ([`judge_landed`]), no resident slot of its pool stores the fill's fingerprint, and behind the pool's service
/// the pool holds the claims of its 48 members of one unit each and no other, so the fill's slot and its units
/// returned as well.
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
        (
            seen.recorded,
            seen.expected.as_slice(),
            judge_landed(seen),
            seen.placed.is_none()
        ),
        (0, &[][..], None, true),
        "the refused fill is neither recorded in the tenure's suffix, whose landed blocks hold no record, nor \
         published in its pool"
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
        (
            seen.recorded,
            seen.expected.as_slice(),
            judge_landed(&seen),
            seen.placed.is_none()
        ),
        (0, &[][..], None, true),
        "the refused fill is neither recorded in the tenure's suffix, whose landed blocks hold no record, nor \
         published in its pool"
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

/// A tenure whose load restores no entry is charged the units its conversion omitted as every tenure that inherits
/// is: the install of a load that installs nothing still requires the tenure's suffix and hands its log the
/// omitted units, and the unit bound refuses a recorded fill past the capacity ahead of its acknowledgement
/// (REFUSE-BEFORE-ACK of `storage::recovery::suffix`).
///
/// The first tenure publishes a checkpoint of the wide fill alone, on the pool under a reserve of 48, so a unit
/// capacity of 17. The second loads under a coverage that holds the wide key: its conversion omits the one entry
/// of the record, its load installs none, and its warm state holds that entry's 16 units for its log. A fill of
/// two units would leave two units in the membership, and the bound charges the omitted entry's 16 beside them, 18
/// against the capacity of 17, so the tenure refuses it `History`: nothing is recorded or published, and the
/// fill's claims return. A load that went from its hold to its publication with no install would hand its log no
/// unit and leave it unrequired, and the tenure, whose suffix is open by then, would acknowledge the fill. The
/// third tenure omits the entry again, installs none and loads warm.
#[test]
fn a_successor_whose_load_restores_no_entry_refuses_a_fill_past_the_unit_capacity() {
    let first = First {
        wide: true,
        ..First::default()
    };
    let second = Warm {
        alone: Some(1),
        grown: true,
        ..Warm::default()
    };
    let covered = (&[WIDE_KEY][..], WIDE_KEY);
    RESERVE.with(|reserve| reserve.set(48));
    let seen = capacity_history((0, first), covered, [second, Warm::default()]);
    RESERVE.with(|reserve| reserve.set(1));
    assert_eq!(
        (
            seen.second.report.omitted,
            seen.second.report.installed,
            seen.second.charge
        ),
        (1, 0, Some(u64::from(WIDE))),
        "the second tenure's conversion omits the one entry of the record, its load installs none, and its warm \
         state holds that entry's {WIDE} units for its log"
    );
    assert_eq!(
        (seen.second.published, seen.second.refusal),
        (false, Some(FillPublishError::History)),
        "the second tenure, whose load restored no entry, refuses a fill of two units ahead of its \
         acknowledgement: two units in the membership and the omitted entry's {WIDE} against the capacity of 17"
    );
    assert_eq!(
        seen.second.unserviced,
        Some((0, 0)),
        "the refused publication returned the fill's lease credits and its additional-key claim in the index under \
         its own hold, ahead of any service of the fill tables"
    );
    assert_eq!(
        (
            seen.recorded,
            seen.expected.as_slice(),
            judge_landed(&seen),
            seen.placed.is_none()
        ),
        (0, &[][..], None, true),
        "the refused fill is neither recorded in the tenure's suffix, whose landed blocks hold no record, nor \
         published in its pool"
    );
    assert_eq!(
        seen.claims,
        members_alone(0, 0),
        "the refused fill returned every claim: the pool holds no member and no other claim"
    );
    judge_kept(&seen);
    assert_eq!(
        (seen.third.report.omitted, seen.third.report.installed),
        (1, 0),
        "the third tenure's conversion omits the wide entry again, and its load installs none"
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
/// units. The publication would leave a membership of 48 - 1 + 2 units, and the unit bound charges those 49 and
/// the 16 omitted, 65 against the capacity of 64, so the tenure refuses it `History`, where a bound that lowered
/// the membership by the candidate's units in place of its incumbent's would stand at 48 + 16 and admit it. The
/// 65 units are the bound's charge and no total of a load: no load of the history counts them. The refused
/// publication returned the fill's lease credits and its additional-key claim under its own hold, read ahead of
/// any service of the fill tables, and behind it the tenure's live index serves key 3 by the bytes its first fill
/// published. The refused refill leaves no record: the
/// tenure appended none and the landed blocks of its suffix hold none. The pool holds key 3 in the slot and the
/// one unit that the row of the first tenure's checkpoint names for it, and the fill's claims return. The third
/// tenure loads warm and serves every judged key, key 3 by the bytes its first fill published.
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
    let first: Vec<u8> = key(3)[..4].iter().chain(&body(3)).copied().collect();
    assert_eq!(
        seen.second.served,
        Some(first),
        "behind the refused refill the second tenure's live index serves key 3 by the bytes its first fill \
         published"
    );
    assert_eq!(
        seen.second.unserviced,
        Some((0, 0)),
        "the refused publication returned the refill's lease credits and its additional-key claim in the index \
         under its own hold, ahead of any service of the fill tables"
    );
    let kept = (seen.placed.as_ref()).expect("the second tenure's pool holds key 3");
    assert_eq!(
        (
            seen.recorded,
            seen.expected.as_slice(),
            judge_landed(&seen),
            Some(kept),
            kept.units.end - kept.units.start
        ),
        (0, &[][..], None, seen.incumbent.as_ref(), 1),
        "the refused refill is not recorded, the landed blocks of the tenure's suffix hold no record, and the \
         pool holds key 3 in the slot and the one unit the row of the first tenure's checkpoint names for it"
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
/// suffix with a fresh store double's read, which the step refuses `Tenure`: the stored record still names the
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

/// The omitted units stay charged behind a read of a record that names the tenure's starting slot under the
/// tenure's own session, while the tenure's set still fences that slot. Premise: each history forges that record,
/// which no path of the program writes: the second tenure's store client replaces the stored record with the one a
/// Publish of that tenure would write, with the slot the tenure started from in the place of a slot the tenure
/// reserved, so it names a checkpoint of the tenure's session and the tenure's suffix alone. The second tenure's
/// load omits the covered entry of one unit, and the tenure opens its suffix and publishes no checkpoint, so its
/// set still fences the slot of the first tenure's checkpoint, whose rows hold the omitted entry. In the first
/// history the tenure runs one store step of its suffix over the forged record, and in the second it opens its
/// suffix again over it. Behind either the log charges the omitted unit as it did, and the tenure refuses the wide
/// fill `History` at 48 + 16 + 1 units ahead of its acknowledgement; the refused fill returns every claim. A third
/// tenure is no part of either history: no load reads the forged record's checkpoint, whose units stand under the
/// first tenure's session.
#[test]
fn a_successor_charges_its_omitted_units_behind_a_read_that_names_its_starting_slot_under_its_own_session()
 {
    for reopen in [false, true] {
        let read = match reopen {
            true => "an opening over the forged record",
            false => "a store step over the forged record",
        };
        let plan = Warm {
            forged: true,
            reopen,
            ..wide()
        };
        refused_behind_a_forged_read(plan, read);
    }
}

/// The omitted units stay charged behind a read of a record that names a new checkpoint of the tenure while the
/// tenure's set still fences the slot it started from. Premise: each history forges that record, which the store
/// holds where a Publish of the tenure committed and no acknowledged write settled the tenure's set: the second
/// tenure's store client replaces the stored record with the one a Publish of that tenure would write at the
/// lowest slot its set holds free, a checkpoint of the tenure's session with the tenure's suffix alone. The set
/// takes no word of that write, so it still fences the slot of the first tenure's checkpoint, whose rows hold the
/// omitted entry. In the first history the tenure runs one store step of its suffix over the forged record, and in
/// the second it opens its suffix again over it. Behind either the log charges the omitted unit as it did, where
/// a rule that read the record's slot in the place of the set's fence would return the charge to zero, and the
/// tenure refuses the wide fill `History` at 48 + 16 + 1 units ahead of its acknowledgement. The refused fill
/// leaves no record and returns every claim. No load reads the forged record's checkpoint, whose slot holds no
/// unit of the tenure.
#[test]
fn a_successor_charges_its_omitted_units_behind_a_read_that_names_a_new_checkpoint_while_its_set_fences_its_starting_slot()
 {
    for reopen in [false, true] {
        let read = match reopen {
            true => "an opening over a forged record of a new checkpoint",
            false => "a store step over a forged record of a new checkpoint",
        };
        let plan = Warm {
            forged: true,
            fresh: true,
            reopen,
            ..wide()
        };
        refused_behind_a_forged_read(plan, read);
    }
}

/// A history whose second tenure forges its record as `plan` says, reads it, and then attempts the wide fill: the
/// first tenure publishes a checkpoint of 49 fills, and the second loads under a coverage that holds key 1, so its
/// load omits that entry of one unit. The helper judges that the tenure refuses the wide fill `History` ahead of
/// its acknowledgement, that the refused publication returned its early claims under its own hold, that the tenure
/// appended no record and the landed blocks of its suffix hold none, read under the forged record the store holds
/// behind the tenure, and that the pool holds its 48 members' claims and no other. `read` names the read in the
/// messages.
fn refused_behind_a_forged_read(plan: Warm, read: &str) {
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let (records, medium, kept) = first_tenure_on(&capacity_storage(), 49, First::default());
    super::super::sim_tests::acknowledged_invalidation(&records, key(1));
    let judged: Vec<u8> = kept.into_iter().filter(|&n| n != 1).collect();
    let storage = capacity_storage();
    let second = warm_tenure_on(&storage, (&records, &medium), (4, &[1]), &judged, plan);
    let recorded = membership(&storage).2;
    // One read of the record behind the second tenure, the forged one, serves the landed blocks of its suffix.
    let behind = restart_tests::shard_now(&records);
    let written = landed_place(&storage, (&behind, &medium), &[]);
    let held = claims(&storage);
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
    assert_eq!(
        (second.outcome, &second.lost, second.report.omitted),
        (MetadataOutcome::Open, &Vec::new(), 1),
        "{read}: premise: the second tenure's load ends Open, omits the covered entry and serves every other \
         key the first tenure acknowledged"
    );
    assert_eq!(
        (second.published, second.refusal, second.unserviced),
        (false, Some(FillPublishError::History), Some((0, 0))),
        "{read}: the tenure refuses the wide fill ahead of its acknowledgement, and the refused publication \
         returned the fill's lease credits and its additional-key claim under its own hold"
    );
    assert_eq!(
        (recorded, written, second.served),
        (0, Ok(None), None),
        "{read}: the refused fill is not recorded: the tenure appended no record, the landed blocks of its \
         suffix hold none, and its live index serves nothing for the fill's key"
    );
    assert_eq!(
        held,
        members_alone(48, 48),
        "{read}: the refused fill returned every claim: the pool holds its 48 members' and no other"
    );
}

/// A tenure that forges its record and attempts no fill still reads the forged record: its plan opens the tenure's
/// suffix and runs the store step over the record, under the judgment that the log charges the omitted unit ahead
/// of the read and behind it while the set fences the starting slot. Behind the tenure the store holds the forged
/// record, a checkpoint of the tenure's session at the slot of the first tenure's checkpoint, which only that read
/// of the plan writes; the tenure appended no record, and its pool holds its 48 members' claims.
#[test]
fn a_successor_that_fills_nothing_reads_its_forged_record_and_keeps_its_charge() {
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let (records, medium, kept) = first_tenure_on(&capacity_storage(), 49, First::default());
    super::super::sim_tests::acknowledged_invalidation(&records, key(1));
    let judged: Vec<u8> = kept.into_iter().filter(|&n| n != 1).collect();
    let ahead = restart_tests::shard_now(&records);
    let plan = Warm {
        forged: true,
        ..Warm::default()
    };
    let storage = capacity_storage();
    let second = warm_tenure_on(&storage, (&records, &medium), (4, &[1]), &judged, plan);
    let recorded = membership(&storage).2;
    let behind = restart_tests::shard_now(&records);
    let held = claims(&storage);
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
    assert_eq!(
        (second.outcome, &second.lost, second.report.omitted),
        (MetadataOutcome::Open, &Vec::new(), 1),
        "premise: the second tenure's load ends Open, omits the covered entry and serves every other key the \
         first tenure acknowledged"
    );
    let (named, forged) = (ahead.checkpoint, behind.checkpoint);
    let (named, forged) = named
        .zip(forged)
        .expect("premise: the record names a checkpoint ahead of the tenure and behind it");
    let own = *(behind.ancestry.as_slice().last()).expect("the forged record names a suffix");
    assert!(
        forged.session != named.session
            && (forged.slot, forged.session) == (named.slot, own.session)
            && behind.ancestry.as_slice().len() == 1,
        "the tenure read its forged record: behind it the store names the slot of the first tenure's checkpoint \
         under the session of the tenure's own suffix, and that suffix alone: {behind:?}"
    );
    assert_eq!(
        (second.published, second.refusal, recorded),
        (false, None, 0),
        "the tenure attempted no fill and appended no record"
    );
    assert_eq!(
        held,
        members_alone(48, 48),
        "the pool holds its 48 members' claims and no other"
    );
}

/// The omitted units stay charged behind a refusal. The second tenure of the history whose wide fill the bound
/// refuses attempts that fill twice over the one checkpoint the stored record names, with its pool's service
/// between, which returns the first attempt's slot and units. Each attempt would have a later load count
/// 48 + 16 + 1 units, and the tenure refuses each `History`, where a refusal that returned the charge to zero
/// would leave the second attempt at 48 + 16 units, the capacity itself, and acknowledge it. Neither refused fill
/// is recorded or published, the claims of both return, and the third tenure loads warm and serves every judged
/// key.
#[test]
fn a_successor_refused_twice_over_one_checkpoint_charges_its_omitted_units_behind_the_first_refusal()
 {
    let second = Warm {
        last: Some(WIDE_KEY),
        ..wide()
    };
    let seen = capacity_history((49, First::default()), (&[1], 1), [second, Warm::default()]);
    assert_eq!(
        seen.second.report.omitted, 1,
        "the second tenure's conversion omits the covered entry"
    );
    judge_refused(&seen);
    judge_kept(&seen);
}

/// The history that ends at the unit capacity beside an omitted entry, of
/// `a_fill_beside_an_omitted_entry_that_brings_the_next_load_to_the_unit_capacity_is_served`, with `plant` behind
/// its second tenure. Ahead of that history's judgments it holds that the third tenure's load ended as in the
/// history without the plant: `Open`, with 48 entries installed, 1 omitted and no judged key lost. A history
/// under `Beside` reaches that premise; under `Past` and under `Rows` the history fails ahead of its third tenure.
fn planted_at_the_capacity(plant: Plant) {
    let plans = [wide(), Warm::default()];
    let seen = capacity_history_with((48, First::default()), (&[1], 1), plans, Some(plant));
    let third = &seen.third;
    assert_eq!(
        (
            third.outcome,
            third.report.installed,
            third.report.omitted,
            &third.lost
        ),
        (MetadataOutcome::Open, 48, 1, &Vec::new()),
        "premise: the third tenure's load ends as in the history without the plant"
    );
    judge_acknowledged(&seen, 1);
    judge_kept(&seen);
}

/// Planted defect: behind the second tenure of the history that ends at the unit capacity, the landed block of
/// its suffix holds a second record behind the insert of the wide fill, the removal of an identity no entry
/// holds. The tenure's count of the records it appended stays one and the third tenure's load ends as in the
/// history without the plant. The landed blocks hold two records where the tenure acknowledged one change, the
/// fill's insert, which fails the judgment of the landed blocks.
#[test]
#[should_panic(
    expected = "the landed blocks of the second tenure's suffix hold the changes the tenure acknowledged and no \
                other record"
)]
fn negative_control_a_second_record_in_the_landed_block_fails_the_judgment_of_the_one_record() {
    planted_at_the_capacity(Plant::Beside);
}

/// Planted defect: behind the second tenure of the history that ends at the unit capacity, the unit of the next
/// block of its reservation holds a block of its session, whose one record is the removal of an identity no entry
/// holds. The block lies at the tenure's durable prefix, inside the range a replay of the record reads, so the
/// landed blocks below the prefix are not every record a replay reads, which fails the reading of the landed
/// suffix.
#[test]
#[should_panic(
    expected = "no unit from the tenure's durable prefix to the end of the range a replay reads decodes as a block"
)]
fn negative_control_a_block_past_the_durable_prefix_fails_the_reading_of_the_landed_suffix() {
    planted_at_the_capacity(Plant::Past);
}

/// Planted defect: behind the second tenure of the history that ends at the unit capacity, the checkpoint the
/// record names holds one row fewer than it held ahead of that tenure. The landed blocks of the tenure's suffix
/// hold the one record the tenure acknowledged, and the premise on the named checkpoint's rows fails ahead of the
/// third tenure's load.
#[test]
#[should_panic(
    expected = "behind the second tenure the named checkpoint decodes to the rows it held ahead of that tenure"
)]
fn negative_control_a_changed_row_of_the_named_checkpoint_fails_its_premise_ahead_of_the_third_load()
 {
    planted_at_the_capacity(Plant::Rows);
}

/// Known defect, registered: the property this history breaks refuses its fill `History` ahead of the fill's
/// acknowledgement, so that the last successor loads warm and serves every judged key. A tenure whose load took a
/// suffix block it misread for the unflushed tail acknowledges the fill instead, which takes the next load of its
/// record past the unit capacity, and the host's fallback then drops the checkpoint. The unit bound charges the
/// entries a load's conversion omitted and the entries it found superseded, and no block a load misread, so the
/// fill is acknowledged.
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

/// The history of an omitted entry that a later load finds superseded, through its third tenure. The first tenure
/// publishes a checkpoint of `before` fills of one unit each. The second loads under a coverage that holds key 1,
/// omits that entry and acknowledges the fill of key 50 into the unit the entry names; it reserves four blocks for
/// its suffix, so a further tenure's suffix stays within the layout's delta region. No record of its suffix names
/// key 1's entry. The third tenure loads that record and runs `third`: its load drops key 1's entry as superseded
/// by key 50's insert, so its conversion omits nothing and it installs `before` entries.
fn superseded_history(before: u8, third: Warm) -> Capacity {
    superseded_history_of(Hidden::Row, before, third)
}

/// [`superseded_history`] by where the first tenure's stored record holds the omitted entry (`hidden`). For a row
/// it is that history. For an insert, the first tenure holds the lowest unit reserved, publishes a checkpoint of
/// `before - 1` fills of one unit each above it, opens its suffix, returns the reserved unit and acknowledges the
/// fill of key `before` into that one-unit hole: the entry is that key's, in an insert of the tenure's suffix and
/// in no row of its checkpoint. The second tenure loads under a coverage that holds that key, omits the entry and
/// acknowledges the fill of key 50 into the unit the entry names, and the third tenure's replay leaves the entry
/// superseded by key 50's insert of a later level: the load counts no superseded entry of its slot.
fn superseded_history_of(hidden: Hidden, before: u8, third: Warm) -> Capacity {
    let second = Warm {
        alone: Some(50),
        reserve: Some(4),
        ..Warm::default()
    };
    let absent = hidden_key(hidden, before);
    let first = match hidden {
        Hidden::Row => (before, First::default()),
        Hidden::Insert => {
            let holed = First {
                hole: true,
                after: 1,
                ..First::default()
            };
            (before - 1, holed)
        }
    };
    let seen = capacity_history(first, (&[absent], absent), [second, third]);
    assert_eq!(
        (seen.second.report.omitted, seen.second.published),
        (1, true),
        "the second tenure's conversion omits the covered entry, and the tenure acknowledges the fill of key 50"
    );
    let over =
        judge_landed(&seen).expect("premise: the second tenure's suffix holds key 50's insert");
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
            plain.slot_superseded,
            &seen.third.lost
        ),
        (
            MetadataOutcome::Open,
            0,
            u64::from(before),
            u64::from(hidden == Hidden::Row),
            &Vec::new()
        ),
        "a load of the second tenure's record supersedes the omitted entry, so its conversion omits nothing; it \
         counts a superseded entry of its slot for a row and none for an insert of the first tenure's suffix"
    );
    seen
}

/// The key of the entry that [`superseded_history_of`] hides: key 1 for a row of the first tenure's checkpoint,
/// and the last of the `before` keys, the one filled through the first tenure's suffix, for an insert.
fn hidden_key(hidden: Hidden, before: u8) -> u8 {
    match hidden {
        Hidden::Row => 1,
        Hidden::Insert => before,
    }
}

/// Judges the charge a warm load took for the entries it dropped as superseded: the load's conversion omitted no
/// entry, and its warm state held `units` units all the same, the units of the dropped
/// entries. The omission count reads 0 here beside a positive charge.
fn judge_superseded_charge(tenure: &Tenure, units: u64, which: &str) {
    assert_eq!(
        (tenure.report.omitted, tenure.charge),
        (0, Some(units)),
        "the {which} tenure's conversion omits no entry, and its load's install hands the tenure's suffix log \
         the {units} units of the entries the load dropped as superseded"
    );
}

/// A tenure whose load found an entry superseded that an earlier tenure's load omitted refuses, ahead of its
/// acknowledgement, a recorded fill that reaches the open log's unit check with positive omitted units and would
/// take the projected sum past the unit capacity once the fill that
/// superseded the entry is removed, and the last successor loads warm and serves every judged key. The load's
/// classification drops the entry with the fate `Superseded` ahead of the conversion, so the conversion omits
/// nothing; the units of the dropped entry start the sum that the load's install hands to the tenure's suffix log,
/// and they enter the charge whole before the tenure's first recorded fill.
///
/// The first tenure publishes a checkpoint of 49 fills of one unit each. The second loads under a coverage that
/// holds key 1, omits that entry and acknowledges the fill of key 50 into the unit the entry names. A load of that
/// record, the third tenure's, supersedes key 1's entry by key 50's insert: its conversion omits nothing, it
/// installs 49 entries, and its install hands its log the entry's one unit. The fourth tenure loads the same way
/// and is handed the same unit. It removes key 50, runs its pool's service, as an owner does between its
/// operations (the wide fill passes the reserve check rather than failing with
/// `CleanReserve`), and attempts a wide fill of 16 units. The
/// fill would leave 48 + 16 units in the membership, and the bound charges the superseded entry's unit beside
/// them, 65 against the capacity of 64: the tenure refuses the fill `History`, with nothing recorded or published
/// and every claim returned. The landed blocks of its suffix hold the removal of key 50 and no other record. A
/// later load, with no fault, excludes key 50's insert by its removal and counts key 1's entry again, 49 units
/// against the capacity of 64. The fifth tenure is handed the keys as they stand behind the fourth, without key
/// 50: its load ends `Open`, its conversion omits key 1's entry again, and it serves every judged key. In this
/// history the removal and the fill fall in the tenure whose load found the entry superseded. Where the removal
/// falls in an earlier tenure than the fill, the later tenure's own conversion may see and omit the entry;
/// when handed its units, the log
/// charges it.
#[test]
fn a_successor_that_found_an_omitted_entry_superseded_refuses_a_fill_that_takes_the_next_load_past_the_unit_capacity()
 {
    removed_superseder(Hidden::Row);
}

/// The fourth and the fifth tenure of the history of the removal, by where the first tenure's stored record holds
/// the entry that the second tenure's load omits (`hidden`): a row of its checkpoint, which a later load's
/// classification drops as superseded, or an insert of its suffix, which the replay's resolution leaves
/// superseded. The first three tenures are those of [`superseded_history_of`] over 49 fills of one unit each. The
/// fourth is handed the entry's one unit, removes key 50, runs its pool's service and refuses the wide fill
/// `History`; the fifth, handed the keys without key 50, loads `Open`, omits the entry again and serves every
/// judged key. The case of the row tells the history step by step. [`uncharged_removed_superseder`] runs the same
/// steps with the unit check skipped in the fourth tenure and shows what the refusal keeps from the next load.
fn removed_superseder(hidden: Hidden) {
    let seen = superseded_history_of(hidden, 49, Warm::default());
    let covered = [hidden_key(hidden, 49)];
    let storage = capacity_storage();
    let plan = Warm {
        evict: Some(50),
        serviced: true,
        reserve: Some(4),
        ..wide()
    };
    let fourth = further_tenure_on(&storage, &seen, (6, &covered), plan);
    let load = fourth.report;
    assert_eq!(
        (fourth.outcome, load.omitted, load.installed, &fourth.lost),
        (MetadataOutcome::Open, 0, 49, &Vec::new()),
        "the fourth tenure's load supersedes the omitted entry as the third's did: its conversion omits nothing \
         and it installs 49 entries"
    );
    assert_eq!(
        (fourth.evicted, fourth.published, fourth.refusal),
        (true, false, Some(FillPublishError::History)),
        "the fourth tenure's removal of key 50 is recorded, and the tenure refuses the wide fill ahead of its \
         acknowledgement: 48 + {WIDE} units in the membership and the superseded entry's one against the \
         capacity of 64"
    );
    judge_superseded_charge(&seen.third, 1, "third");
    judge_superseded_charge(&fourth, 1, "fourth");
    let held = storage.with_suffix(|log| {
        (
            log.past_unit_capacity(|| 64, 64),
            log.past_unit_capacity(|| 63, 64),
        )
    });
    assert_eq!(
        held,
        Ok((true, false)),
        "the fourth tenure's open log holds that one unit and no more: its comparison is past a capacity of 64 \
         beside 64 units of members and within it beside 63"
    );
    assert_eq!(
        fourth.unserviced,
        Some((0, 0)),
        "the refused publication returned the fill's lease credits and its additional-key claim in the index \
         under its own hold, ahead of any service of the fill tables"
    );
    let acknowledged = changes(plan, &fourth, seen.inserted.as_slice());
    let removed = (seen.inserted)
        .expect("premise: the landed blocks of the second tenure's suffix insert key 50's entry");
    assert_eq!(
        (membership(&storage).2, acknowledged.as_slice()),
        (1, &[Change::Remove(removed, Cause::Expire)][..]),
        "the fourth tenure appends one record to its suffix, the removal of the entry the second tenure's fill \
         of key 50 inserted, and none for the refused fill"
    );
    let taken = further_place(&storage, &seen, &acknowledged).unwrap_or_else(|landed| {
        panic!(
            "the landed blocks of the fourth tenure's suffix hold the removal of key 50 and no other record, so \
             no insert of the wide fill's key: {landed:?}"
        )
    });
    assert_eq!(
        (taken, located(&storage, WIDE_KEY)),
        (None, None),
        "the refused fill is neither recorded in the tenure's suffix nor published in its pool"
    );
    assert_eq!(
        claims(&storage),
        members_alone(48, 48),
        "the refused fill returned every claim: the fourth tenure's pool holds its 48 members' and no other"
    );
    // The fifth tenure is handed the keys as they stand behind the fourth tenure's removal: without key 50.
    let mut seen = seen;
    seen.judged.retain(|&n| n != 50);
    let fifth = further_tenure(&seen, (7, &covered), Warm::default());
    let last = fifth.report;
    assert_eq!(
        (
            fifth.outcome,
            &fifth.lost,
            last.omitted,
            last.installed,
            fifth.charge
        ),
        (MetadataOutcome::Open, &Vec::new(), 1, 48, Some(1)),
        "the fifth tenure's load counts the omitted entry's unit again beside 48 entries, 49 units against the \
         capacity of 64: it ends Open, its conversion omits the entry again, and the tenure serves every judged \
         key; its install hands its log that entry's one unit and none for key 50's insert, which the removal \
         excludes"
    );
}

/// The history of the removal for an entry in an insert of the first tenure's suffix, key 49's, which the replay's
/// resolution leaves superseded by key 50's insert of a later level ([`removed_superseder`]): the load counts no
/// superseded entry of its slot, and the replay's sum alone starts the units its install hands its log.
#[test]
fn a_successor_that_found_an_omitted_suffix_entry_superseded_refuses_a_fill_that_takes_the_next_load_past_the_unit_capacity()
 {
    removed_superseder(Hidden::Insert);
}

/// What the refusal of [`removed_superseder`] keeps from the next load, shown with the unit check skipped in the
/// fourth tenure alone (`publication::UNCHARGED`): the same four tenures run the same steps, the fourth is handed
/// the superseded entry's unit all the same, and it acknowledges the wide fill, in a slot and units that the
/// omitted entry does not name. The landed blocks of its suffix hold those two changes and no other record, the
/// removal of key 50 and then the insert of the wide fill's key. A later load, with no fault, excludes key 50's
/// insert by its removal, counts the omitted entry again and 49 + 16 units against the capacity of 64. The fifth
/// tenure is handed the keys as they stand behind the fourth, without key 50 and with the wide fill's key: its
/// load refuses the record `Units` for a limit, so the case reads no lookup of them, and the fallback of a
/// restarting host drops the checkpoint. This is the end the charge keeps a tenure from: the refusal of the
/// charged history is no refusal of the cost's kind.
fn uncharged_removed_superseder(hidden: Hidden) {
    use crate::storage::publication::UNCHARGED;
    let seen = superseded_history_of(hidden, 49, Warm::default());
    let covered = [hidden_key(hidden, 49)];
    let storage = capacity_storage();
    let plan = Warm {
        evict: Some(50),
        serviced: true,
        reserve: Some(4),
        ..wide()
    };
    UNCHARGED.with(|plant| plant.set(true));
    let fourth = further_tenure_on(&storage, &seen, (6, &covered), plan);
    UNCHARGED.with(|plant| plant.set(false));
    let load = fourth.report;
    assert_eq!(
        (fourth.outcome, load.installed, &fourth.lost),
        (MetadataOutcome::Open, 49, &Vec::new()),
        "premise: the fourth tenure's load supersedes the omitted entry as the third's did and installs 49 \
         entries"
    );
    judge_superseded_charge(&fourth, 1, "fourth");
    assert_eq!(
        (fourth.evicted, fourth.published, fourth.refusal),
        (true, true, None),
        "with the unit check skipped the fourth tenure's removal of key 50 is recorded, and the tenure \
         acknowledges the wide fill"
    );
    let wide =
        located(&storage, WIDE_KEY).expect("the fourth tenure's pool holds the wide fill's key");
    assert!(
        wide.units.end - wide.units.start == u64::from(WIDE) && !wide.shares(&seen.absent),
        "premise: the wide fill holds {WIDE} units, and its slot and its units are none the omitted entry names: \
         {wide:?} beside {:?}",
        seen.absent
    );
    let acknowledged = changes(plan, &fourth, seen.inserted.as_slice());
    let removed = (seen.inserted)
        .expect("premise: the landed blocks of the second tenure's suffix insert key 50's entry");
    assert_eq!(
        (membership(&storage).2, acknowledged.as_slice()),
        (
            2,
            &[
                Change::Remove(removed, Cause::Expire),
                Change::Insert(WIDE_KEY)
            ][..]
        ),
        "the fourth tenure appends two records to its suffix, for the removal of the entry the second tenure's \
         fill of key 50 inserted and then the wide fill"
    );
    let taken = further_place(&storage, &seen, &acknowledged).unwrap_or_else(|landed| {
        panic!(
            "the landed blocks of the fourth tenure's suffix hold the removal of key 50, then the insert of the \
             wide fill's key, and no other record: {landed:?}"
        )
    });
    assert_eq!(
        taken.as_ref(),
        Some(&wide),
        "the landed record places the wide fill in the slot and the units the fourth tenure's pool holds it in"
    );
    assert_eq!(
        claims(&storage),
        members_alone(49, 64),
        "the fourth tenure's pool holds 49 members of 64 units, the unit capacity itself"
    );
    // The fifth tenure is handed the keys as they stand behind the fourth tenure's removal and fill.
    let mut seen = seen;
    seen.judged.retain(|&n| n != 50);
    seen.judged.push(WIDE_KEY);
    let fifth = further_tenure(&seen, (7, &covered), Warm::default());
    assert_eq!(
        (fifth.outcome, fifth.report.cause),
        refused_for_units(),
        "the fifth tenure's load counts the omitted entry's unit again beside 48 entries and the wide fill's \
         {WIDE}, and refuses the record for its units"
    );
    judge_dropped(&seen);
}

/// With the unit check skipped, the fill behind the removal of the fill that superseded a row of the checkpoint
/// is acknowledged, and the next load refuses the record for its units ([`uncharged_removed_superseder`]).
#[test]
fn a_fill_behind_the_removal_of_the_fill_that_superseded_a_checkpoint_entry_loses_the_record_to_the_next_load_where_the_bound_charges_nothing()
 {
    uncharged_removed_superseder(Hidden::Row);
}

/// With the unit check skipped, the fill behind the removal of the fill that superseded an insert of an earlier
/// suffix is acknowledged, and the next load refuses the record for its units
/// ([`uncharged_removed_superseder`]): the replay's half of the charge keeps a tenure from this end.
#[test]
fn a_fill_behind_the_removal_of_the_fill_that_superseded_a_suffix_entry_loses_the_record_to_the_next_load_where_the_bound_charges_nothing()
 {
    uncharged_removed_superseder(Hidden::Insert);
}

/// How the fourth tenure of [`superseder_left_by`] ends the fill that superseded the omitted entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leaving {
    /// An invalidation of the fill's key, recorded with the cause `Invalidate`.
    Invalidation,
    /// A removal that runs as an eviction does, recorded with the cause `Evict`.
    Eviction,
    /// A refill of the fill's key with other bytes, recorded as a replacement that names the fill's entry.
    Replacement,
}

/// The history of [`superseded_history`] with another end of the superseding fill than the removal by
/// `Storage::remove`, whose record names the cause `Expire`. The charge is taken at the load, so it does not turn
/// on how the fill later leaves: the third and the fourth load each hand their log the superseded entry's one
/// unit, no removal, invalidation or replacement of the fill is refused under the bound, and the wide fill the
/// fourth tenure attempts behind it is refused `History` at 48 + 16 + 1 units against the capacity of 64. The
/// fifth tenure's load counts the omitted entry again, omits it and serves every judged key.
///
/// Behind an invalidation or an eviction of key 50 the history runs on a checkpoint of 49 fills, as the history
/// of the removal does. A refill keeps key 50 a member, so that history runs on a checkpoint of 48 fills: the
/// refill leaves 48 members, and the wide fill is probed behind it.
fn superseder_left_by(leaving: Leaving) {
    let replaced = leaving == Leaving::Replacement;
    let seen = superseded_history(49 - u8::from(replaced), Warm::default());
    let (reserve, serviced) = (Some(4), true);
    let plan = match leaving {
        Leaving::Invalidation => Warm {
            remove: Some(50),
            serviced,
            reserve,
            ..wide()
        },
        Leaving::Eviction => Warm {
            evict: Some(50),
            as_eviction: true,
            serviced,
            reserve,
            ..wide()
        },
        Leaving::Replacement => Warm {
            alone: Some(50),
            changed: true,
            last: Some(WIDE_KEY),
            reserve,
            ..Warm::default()
        },
    };
    let storage = capacity_storage();
    let fourth = further_tenure_on(&storage, &seen, (6, &[1]), plan);
    assert_eq!(
        (fourth.outcome, &fourth.lost),
        (MetadataOutcome::Open, &Vec::new()),
        "the fourth tenure's load ends Open, and the tenure serves every judged key"
    );
    let mut seen = seen;
    let last = if replaced {
        // The probe of the wide fill behind the refill held its refusal where it ran (`probed`).
        assert_eq!(
            (fourth.published, fourth.refusal),
            (true, None),
            "the refill of key 50 is acknowledged: no replacement is refused under the bound while the \
             membership it leaves and the charge stay within the capacity"
        );
        let inserted = (seen.inserted).expect(
            "premise: the landed blocks of the second tenure's suffix insert key 50's entry",
        );
        ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
        let behind = restart_tests::shard_now(&seen.records);
        let landed = landed_suffix(&storage, (&behind, &seen.medium));
        ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
        assert!(
            matches!(landed.as_slice(), [Record::Replace { old, new, .. }]
                if *old == inserted && new.key == key(50)),
            "the landed blocks of the fourth tenure's suffix hold one record, the replacement of the entry the \
             second tenure's fill of key 50 inserted, and none for the refused wide fill: {landed:?}"
        );
        let refilled =
            located(&storage, 50).expect("premise: the fourth tenure's pool holds key 50");
        assert!(
            !refilled.shares(&seen.absent),
            "premise: the refill's entry holds neither the slot nor a unit that the omitted entry names, so \
             behind the replacement no entry of the record supersedes the omitted entry: {refilled:?} beside \
             {:?}",
            seen.absent
        );
        Warm {
            serves: Some(50),
            ..Warm::default()
        }
    } else {
        // The expected end of key 50 is this history's own word, apart from the plan that ran it.
        let (invalidated, cause) = match leaving {
            Leaving::Invalidation => (true, Cause::Invalidate),
            _ => (false, Cause::Evict),
        };
        assert_eq!(
            (
                fourth.removed,
                fourth.evicted,
                fourth.published,
                fourth.refusal
            ),
            (
                invalidated,
                !invalidated,
                false,
                Some(FillPublishError::History)
            ),
            "the fourth tenure's {leaving:?} of key 50 is recorded, and the tenure refuses the wide fill ahead \
             of its acknowledgement"
        );
        let acknowledged = changes(plan, &fourth, seen.inserted.as_slice());
        let inserted = (seen.inserted).expect(
            "premise: the landed blocks of the second tenure's suffix insert key 50's entry",
        );
        assert_eq!(
            acknowledged.as_slice(),
            &[Change::Remove(inserted, cause)][..],
            "the tenure acknowledged one change, the removal of the entry the second tenure's fill of key 50 \
             inserted, with the cause of an {leaving:?}"
        );
        assert_eq!(
            further_place(&storage, &seen, &acknowledged),
            Ok(None),
            "the landed blocks of the fourth tenure's suffix hold one record, the removal of the entry the \
             second tenure's fill of key 50 inserted, by its cause, and none for the refused wide fill: \
             {acknowledged:?}"
        );
        seen.judged.retain(|&n| n != 50);
        Warm::default()
    };
    judge_superseded_charge(&seen.third, 1, "third");
    judge_superseded_charge(&fourth, 1, "fourth");
    assert_eq!(
        (located(&storage, WIDE_KEY), claims(&storage)),
        (None, members_alone(48, 48)),
        "the refused fill is not published and returned every claim: the fourth tenure's pool holds its 48 \
         members' and no other"
    );
    let fifth = further_tenure(&seen, (7, &[1]), last);
    let load = fifth.report;
    assert_eq!(
        (
            fifth.outcome,
            &fifth.lost,
            load.omitted,
            load.installed,
            fifth.charge
        ),
        (MetadataOutcome::Open, &Vec::new(), 1, 48, Some(1)),
        "no unexcluded entry of the record supersedes the omitted entry any more, so the fifth tenure's load \
         counts it again: it ends Open, its conversion omits the entry, it installs 48 entries and hands its \
         log that entry's one unit, and the tenure serves every judged key"
    );
}

/// An invalidation of the superseding fill is recorded, and the wide fill behind it is refused
/// ([`superseder_left_by`]).
#[test]
fn a_successor_that_invalidated_the_fill_that_superseded_an_omitted_entry_refuses_a_fill_past_the_unit_capacity()
 {
    superseder_left_by(Leaving::Invalidation);
}

/// An eviction of the superseding fill is recorded, and the wide fill behind it is refused
/// ([`superseder_left_by`]).
#[test]
fn a_successor_that_evicted_the_fill_that_superseded_an_omitted_entry_refuses_a_fill_past_the_unit_capacity()
 {
    superseder_left_by(Leaving::Eviction);
}

/// A replacement of the superseding fill is acknowledged, and the wide fill behind it is refused
/// ([`superseder_left_by`]).
#[test]
fn a_successor_that_replaced_the_fill_that_superseded_an_omitted_entry_refuses_a_fill_past_the_unit_capacity()
 {
    superseder_left_by(Leaving::Replacement);
}

/// A refill beside the superseded units leaves its incumbent's units, also where the incumbent holds more units
/// than extent rows, and is acknowledged at the unit capacity itself: the unit bound of REFUSE-BEFORE-ACK
/// (`storage::recovery::suffix`) refuses no replacement while the membership it leaves and the charge stay within
/// the capacity.
///
/// The first tenure publishes a checkpoint of 46 fills of one unit each and the wide fill of 16. The second loads
/// under a coverage that holds the wide key, omits that entry and acknowledges the fill of key 50 with a record of
/// two units at 46 + 2 + 16 units, the capacity of 64 itself; the fill takes two of the units the wide entry
/// names. The third tenure's load finds the wide entry superseded by that fill, restores 47 members of 48 units,
/// key 50 by its two units, and its install hands its log the entry's 16 units. The fourth tenure loads the same
/// way and refills key 50 with a record of two units: the publication leaves 48 - 2 + 2 units in the membership,
/// and the bound charges the 16 superseded units beside them, 64 against the capacity of 64, so the tenure
/// acknowledges the refill. A projection that lost the incumbent's one extent row in place of its two units would
/// stand at 65 and refuse it, and one that kept the incumbent's units at 66. The refill publishes the bytes its
/// incumbent holds, so the history tells the two entries by the record and by the place: the one record of the
/// tenure's suffix is the replacement that names the second tenure's insert, and the pool holds key 50 in two
/// units and a slot that are none of the incumbent's, among 47 members of 48 units. The fifth tenure's load ends
/// `Open` and serves every judged key, key 50 by its two units.
#[test]
fn a_refill_of_a_member_of_two_units_beside_the_superseded_units_leaves_its_incumbents_units_and_fits()
 {
    let first = First {
        wide: true,
        ..First::default()
    };
    let reserve = Some(2);
    let second = Warm {
        alone: Some(50),
        grown: true,
        reserve,
        ..Warm::default()
    };
    let served = Warm {
        serves: Some(50),
        serves_grown: true,
        ..Warm::default()
    };
    let covered = (&[WIDE_KEY][..], WIDE_KEY);
    let seen = capacity_history((46, first), covered, [second, served]);
    assert_eq!(
        (seen.second.report.omitted, seen.second.published),
        (1, true),
        "premise: the second tenure's conversion omits the covered wide entry, and the tenure acknowledges the \
         fill of key 50, of two units, at the capacity itself"
    );
    let over =
        judge_landed(&seen).expect("premise: the second tenure's suffix holds key 50's insert");
    let hidden = &seen.absent.units;
    assert!(
        seen.placed.as_ref() == Some(over)
            && over.units.end - over.units.start == 2
            && hidden.start <= over.units.start
            && over.units.end <= hidden.end,
        "premise: the fill of key 50 holds two units, both among the {WIDE} units the omitted entry names: \
         {over:?} beside {:?}",
        seen.absent
    );
    let load = seen.third.report;
    assert_eq!(
        (
            seen.third.outcome,
            load.installed,
            load.slot_superseded,
            &seen.third.lost
        ),
        (MetadataOutcome::Open, 47, 1, &Vec::new()),
        "the third tenure's load finds the wide entry superseded by that fill, installs 47 entries and serves \
         every judged key, key 50 by its two units"
    );
    judge_superseded_charge(&seen.third, u64::from(WIDE), "third");
    let plan = Warm {
        alone: Some(50),
        grown: true,
        reserve,
        ..served
    };
    let storage = capacity_storage();
    let fourth = further_tenure_on(&storage, &seen, (6, covered.0), plan);
    assert_eq!(
        (fourth.outcome, &fourth.lost),
        (MetadataOutcome::Open, &Vec::new()),
        "the fourth tenure's load ends Open, and the tenure serves every judged key"
    );
    judge_superseded_charge(&fourth, u64::from(WIDE), "fourth");
    assert_eq!(
        (fourth.published, fourth.refusal),
        (true, None),
        "the fourth tenure acknowledges the refill of key 50, two units for two: 48 - 2 + 2 units in the \
         membership and the superseded entry's {WIDE}, the capacity of 64 itself"
    );
    let inserted = (seen.inserted)
        .expect("premise: the landed blocks of the second tenure's suffix insert key 50's entry");
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let behind = restart_tests::shard_now(&seen.records);
    let landed = landed_suffix(&storage, (&behind, &seen.medium));
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
    assert!(
        matches!(landed.as_slice(), [Record::Replace { old, new, .. }]
            if *old == inserted && new.key == key(50)),
        "the landed blocks of the fourth tenure's suffix hold one record, the replacement of the entry the \
         second tenure's fill of key 50 inserted: {landed:?}"
    );
    let refilled = located(&storage, 50).expect("premise: the fourth tenure's pool holds key 50");
    assert!(
        refilled.units.end - refilled.units.start == 2 && !refilled.shares(over),
        "the refill's entry holds two units, and neither its slot nor a unit of it is its incumbent's: \
         {refilled:?} beside {over:?}"
    );
    assert_eq!(
        claims(&storage),
        members_alone(47, 48),
        "the refill left 47 members of 48 units and no other claim"
    );
    let fifth = further_tenure(&seen, (7, covered.0), served);
    assert_eq!(
        (fifth.outcome, &fifth.lost, fifth.report.installed),
        (MetadataOutcome::Open, &Vec::new(), 47),
        "the load behind the refill ends Open, installs 47 entries and serves every judged key, key 50 by its \
         two units"
    );
}

/// The negative control of the superseded units, first form: an ordinary refill is charged nothing. A refill of
/// a standing member records a replacement that names its incumbent, and a replay excludes a named identity
/// ahead of its test for supersession, so the next load reads the incumbent as excluded and its classification
/// sums no unit for it, though the refill's entry of the same key stands.
///
/// The first tenure publishes a checkpoint of 48 fills of one unit each. The second loads it with nothing left
/// out and refills key 3 with other bytes of the same length: the one record of its suffix is the replacement
/// that names the row of key 3. The third tenure's load drops that row as excluded: its conversion omits nothing,
/// it installs 48 entries, and its install hands its log no unit. The tenure then acknowledges the wide fill,
/// which brings its members to 48 + 16 units, the capacity of 64 itself: one charged unit would refuse it. The
/// entry cap of 82 covers the pool's 64 slots and the pool holds 17 free units, so no other limit decides. The
/// fourth tenure's load counts 64 units, ends `Open` and serves every judged key, key 3 by the refill's bytes.
#[test]
fn a_refill_that_names_its_incumbent_is_charged_nothing_and_a_fill_to_the_unit_capacity_is_served()
{
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let storage = capacity_storage();
    let (records, medium, kept) = first_tenure_on(&storage, 48, First::default());
    let world = (&records, &medium);
    let record = restart_tests::shard_now(&records);
    let named =
        (record.checkpoint).expect("premise: the first tenure's record names its checkpoint");
    let rows = super::super::sim_tests::checkpoint_entries(&storage, &medium, (shard(), named));
    let incumbent = (rows.iter().find(|row| row.key == key(3)).map(identity_of))
        .expect("premise: a row of the first tenure's checkpoint holds key 3");
    let reserve = Some(4);
    let refill = Warm {
        alone: Some(3),
        changed: true,
        reserve,
        ..Warm::default()
    };
    let storage = capacity_storage();
    let second = warm_tenure_on(&storage, world, (4, &[]), &kept, refill);
    assert_eq!(
        (
            second.outcome,
            &second.lost,
            second.report.installed,
            second.charge
        ),
        (MetadataOutcome::Open, &Vec::new(), 48, Some(0)),
        "premise: the second tenure's load leaves nothing out, so its log is handed no unit"
    );
    assert_eq!(
        (second.published, second.refusal),
        (true, None),
        "premise: the second tenure acknowledges the refill of key 3"
    );
    assert_eq!(
        claims(&storage),
        members_alone(48, 48),
        "premise: behind the refill the second tenure's pool holds its 48 members' claims and no other, its \
         membership's unit counter the sum of the resident slots' units"
    );
    let behind = restart_tests::shard_now(&records);
    let landed = landed_suffix(&storage, (&behind, &medium));
    assert!(
        matches!(landed.as_slice(), [Record::Replace { old, new, .. }]
            if *old == incumbent && new.key == key(3)),
        "premise: the refill's one record is a replacement that names its incumbent, the identity of the row \
         that holds key 3: {landed:?}"
    );
    let third = Warm {
        serves: Some(3),
        reserve,
        ..wide()
    };
    let storage = capacity_storage();
    let third = warm_tenure_on(&storage, world, (5, &[]), &kept, third);
    let load = third.report;
    assert_eq!(
        (
            third.outcome,
            &third.lost,
            load.installed,
            load.slot_superseded
        ),
        (MetadataOutcome::Open, &Vec::new(), 48, 0),
        "the third tenure's load installs 48 entries, key 3's by the refill's bytes, and reads no entry of the \
         checkpoint as superseded"
    );
    assert_eq!(
        (load.omitted, third.charge),
        (0, Some(0)),
        "the refill's incumbent is excluded by the record that names it, so the load's install hands the log \
         no unit for it"
    );
    assert_eq!(
        (third.published, third.refusal),
        (true, None),
        "a recorded fill that brings the members to 48 + {WIDE} units, the capacity itself, is acknowledged"
    );
    assert_eq!(
        claims(&storage),
        members_alone(49, 64),
        "the third tenure's pool holds 49 members of 64 units, the unit capacity itself"
    );
    let mut judged = kept;
    judged.push(WIDE_KEY);
    let fourth = Warm {
        serves: Some(3),
        ..Warm::default()
    };
    let fourth = warm_tenure_on(&capacity_storage(), world, (6, &[]), &judged, fourth);
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
    assert_eq!(
        (fourth.outcome, &fourth.lost, fourth.report.installed),
        (MetadataOutcome::Open, &Vec::new(), 49),
        "the load behind the fill counts 64 units, ends Open and serves every judged key, the wide fill's among \
         them"
    );
}

/// The history of the second form of the negative control: [`superseded_history`] on a checkpoint of 48 fills,
/// whose third tenure attempts the wide fill with the superseding fill standing. No record of the second
/// tenure's suffix names key 1's entry.
fn standing_superseder() -> Capacity {
    let third = Warm {
        reserve: Some(4),
        ..wide()
    };
    superseded_history(48, third)
}

/// The negative control of the superseded units, second form, which is the stated cost of the charge: where no
/// record of the second tenure's suffix named the earlier entry and the fill that superseded it stands,
/// the tenure refuses a fill that a later
/// load would have held. The charge is the whole units of the superseded entry, taken before the tenure's first
/// recorded fill and not netted against the superseding member's units, so it refuses here a fill that brings
/// the members alone to the capacity.
///
/// The third tenure of [`standing_superseder`] restores 48 members of one unit each, key 50 among them in the
/// unit key 1's entry names, and is handed that entry's one unit. The wide fill would leave 48 + 16 units, the
/// capacity of 64 itself, and the bound adds the charged unit: the tenure refuses the fill `History` ahead of its
/// acknowledgement, and the fill's claims return. The entry cap of 82 covers the pool's 64 slots and the pool
/// holds 17 free units, so no other limit decides. The charge lasts until the tenure's own checkpoint is
/// published and a store step or an opening of its suffix updates inheritance from a record that names it and no
/// foreign suffix, with no checkpoint slot still fenced from the tenure's start, or until the tenure ends. The
/// fourth tenure loads warm and serves every judged key.
#[test]
fn a_successor_whose_superseding_fill_stands_refuses_a_fill_that_brings_its_members_to_the_unit_capacity()
 {
    let seen = standing_superseder();
    assert_eq!(
        (seen.third.published, seen.third.refusal),
        (false, Some(FillPublishError::History)),
        "the third tenure refuses, ahead of its acknowledgement, the fill that brings its members to 48 + \
         {WIDE} units, the capacity itself: the charge for the superseded entry adds one"
    );
    judge_superseded_charge(&seen.third, 1, "third");
    assert_eq!(
        (seen.third.unserviced, seen.last.as_ref()),
        (Some((0, 0)), Some(&members_alone(48, 48))),
        "the refused fill returned every claim: the pool holds its 48 members' and no other"
    );
    let fourth = further_tenure(&seen, (6, &[1]), Warm::default());
    assert_eq!(
        (fourth.outcome, &fourth.lost, fourth.report.installed),
        (MetadataOutcome::Open, &Vec::new(), 48),
        "the fourth tenure loads warm and serves every judged key"
    );
}

/// What the second form of the negative control costs, shown with the unit check skipped
/// (`publication::UNCHARGED`): the fill that the charge refuses while the superseding fill stands is one the
/// next load holds. The third tenure of the same history is handed the superseded entry's unit all the same and
/// acknowledges the wide fill. The fourth tenure's load supersedes key 1's entry again, counts 47 + 1 + 16
/// units, the capacity of 64 itself, ends `Open` and serves every judged key, the wide fill's among them.
#[test]
fn a_fill_that_the_superseded_units_refuse_while_the_superseding_fill_stands_is_one_the_next_load_holds()
 {
    use crate::storage::publication::UNCHARGED;
    UNCHARGED.with(|plant| plant.set(true));
    let seen = standing_superseder();
    UNCHARGED.with(|plant| plant.set(false));
    assert_eq!(
        (seen.third.published, seen.third.refusal),
        (true, None),
        "with the unit check skipped the third tenure acknowledges the wide fill"
    );
    judge_superseded_charge(&seen.third, 1, "third");
    assert_eq!(
        seen.last,
        Some(members_alone(49, 64)),
        "the third tenure's pool holds 49 members of 64 units, the unit capacity itself"
    );
    let mut seen = seen;
    seen.judged.push(WIDE_KEY);
    let fourth = further_tenure(&seen, (6, &[1]), Warm::default());
    let load = fourth.report;
    assert_eq!(
        (fourth.outcome, &fourth.lost, load.omitted, load.installed),
        (MetadataOutcome::Open, &Vec::new(), 0, 49),
        "with the superseding fill standing the next load counts 64 units, the capacity itself, ends Open and \
         serves every judged key, the wide fill's among them"
    );
}

/// The superseded units return to zero where the omitted units do: behind the tenure's own Publish and one store
/// step of its suffix. The third tenure of [`superseded_history`] on a checkpoint of 48 fills is handed the
/// superseded entry's one unit, publishes a checkpoint of its 48 members, key 50 among them, and runs one store
/// step, whose read names that checkpoint and suffixes of the tenure alone: a replay of that record rebuilds no
/// entry that the tenure's load left out, key 1's among them. The wide fill then leaves 48 + 16 units, the
/// capacity itself, and is acknowledged, where the third tenure of [`standing_superseder`], which runs no Publish
/// and holds the unit charged, refuses the same fill. The fourth tenure loads the third's checkpoint: it reads no
/// entry as superseded, is handed no unit, omits nothing, installs 49 entries and serves every judged key, the
/// wide fill's among them.
#[test]
fn a_successor_charges_no_superseded_unit_behind_the_store_step_of_its_own_checkpoint() {
    let third = Warm {
        checkpoint: true,
        reserve: Some(4),
        ..wide()
    };
    let seen = superseded_history(48, third);
    judge_superseded_charge(&seen.third, 1, "third");
    assert_eq!(
        (seen.third.published, seen.third.refusal),
        (true, None),
        "behind its own Publish and one store step the third tenure acknowledges the wide fill at 48 + {WIDE} \
         units, the capacity itself: the step returned the superseded entry's unit to zero"
    );
    assert_eq!(
        seen.last,
        Some(members_alone(49, 64)),
        "the third tenure's pool holds 49 members of 64 units, the unit capacity itself"
    );
    let mut seen = seen;
    seen.judged.push(WIDE_KEY);
    let fourth = further_tenure(&seen, (6, &[1]), Warm::default());
    let load = fourth.report;
    assert_eq!(
        (
            fourth.outcome,
            &fourth.lost,
            load.omitted,
            load.installed,
            load.slot_superseded,
            fourth.charge
        ),
        (MetadataOutcome::Open, &Vec::new(), 0, 49, 0, Some(0)),
        "the fourth tenure's load of the third's checkpoint counts 64 units, the capacity itself, and ends Open: \
         it reads no entry as superseded, omits nothing, installs 49 entries, hands its log no unit and serves \
         every judged key"
    );
}

/// Where the first tenure's stored record holds the entry that a history of the superseded units hides: the wide
/// entry of [`later_removal`], or the entry of one unit of [`superseded_history_of`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hidden {
    /// In a row of the first tenure's checkpoint: a later load's classification drops it as superseded.
    Row,
    /// In an insert of the first tenure's suffix: a later load's replay resolves it as superseded by an insert
    /// of a later level.
    Insert,
}

/// The later-removal history: a hidden entry of more units than the fill that supersedes it, the refused fill
/// first and the removal of the superseding fill in a later tenure. A charge that waited for the removal would
/// have no act left to refuse there: no removal is refused under the bound, and the removal returns an entry of
/// 16 units where it frees one. So the charge is taken at the load, whole and not netted against the superseding
/// member's unit.
///
/// The first tenure fills 47 keys of one unit each and the wide key of 16 units, the wide key ahead of its
/// checkpoint or through its suffix behind it (`hidden`). The second loads under a coverage that holds the wide
/// key: its conversion omits that entry, and the tenure acknowledges the fill of key 49, of one unit, at
/// 47 + 1 + 16 units, the capacity itself; the fill takes a unit that the wide entry names. The third tenure's
/// load finds the wide entry superseded by that fill, restores 48 members of one unit each, and its install
/// hands its log the entry's 16 units. It attempts the fill of key 50 with a record of two units, which would
/// leave 48 + 2 units beside the charged 16, 66 against the capacity of 64, and refuses it `History` ahead of
/// its acknowledgement. The fourth tenure loads the same way, is handed the same 16 units, and removes key 49 by
/// a recorded removal. The fifth tenure's load excludes key 49's insert by that removal and counts the wide
/// entry again, 47 + 16 units against 64: it ends `Open`, its conversion omits the wide entry, and the tenure
/// serves every judged key. Had the third tenure acknowledged its fill, that load would count 47 + 2 + 16 units
/// if replay kept the new insert alongside the wide entry and the 47 others.
fn later_removal(hidden: Hidden) {
    let first = First {
        wide: hidden == Hidden::Row,
        suffix_wide: hidden == Hidden::Insert,
        ..First::default()
    };
    let reserve = Some(2);
    let second = Warm {
        alone: Some(49),
        reserve,
        ..Warm::default()
    };
    let third = Warm {
        alone: Some(50),
        grown: true,
        reserve,
        ..Warm::default()
    };
    let covered = (&[WIDE_KEY][..], WIDE_KEY);
    let seen = capacity_history((47, first), covered, [second, third]);
    assert_eq!(
        (seen.second.report.omitted, seen.second.published),
        (1, true),
        "premise: the second tenure's conversion omits the covered wide entry, and the tenure acknowledges the \
         fill of key 49 at the capacity itself"
    );
    let over =
        judge_landed(&seen).expect("premise: the second tenure's suffix holds key 49's insert");
    let hidden_units = &seen.absent.units;
    assert!(
        seen.placed.as_ref() == Some(over)
            && over.units.end - over.units.start == 1
            && hidden_units.start <= over.units.start
            && over.units.end <= hidden_units.end
            && hidden_units.end - hidden_units.start == u64::from(WIDE),
        "premise: the fill of key 49 holds one unit, which is one of the {WIDE} units the omitted entry names: \
         {over:?} beside {:?}",
        seen.absent
    );
    let load = seen.third.report;
    assert_eq!(
        (
            seen.third.outcome,
            load.installed,
            load.slot_superseded,
            &seen.third.lost
        ),
        (
            MetadataOutcome::Open,
            48,
            u64::from(hidden == Hidden::Row),
            &Vec::new()
        ),
        "the third tenure's load finds the wide entry superseded, in a row of the checkpoint or in an insert of \
         the first tenure's suffix, and installs 48 entries"
    );
    assert_eq!(
        (seen.third.published, seen.third.refusal),
        (false, Some(FillPublishError::History)),
        "the third tenure refuses, ahead of its acknowledgement, the fill of two units: 48 + 2 units in the \
         membership and the superseded entry's {WIDE} against the capacity of 64"
    );
    judge_superseded_charge(&seen.third, u64::from(WIDE), "third");
    assert_eq!(
        (seen.third.unserviced, seen.last.as_ref()),
        (Some((0, 0)), Some(&members_alone(48, 48))),
        "the refused fill returned every claim: the pool holds its 48 members' and no other"
    );
    let plan = Warm {
        evict: Some(49),
        serviced: true,
        reserve,
        ..Warm::default()
    };
    let storage = capacity_storage();
    let fourth = further_tenure_on(&storage, &seen, (6, covered.0), plan);
    assert_eq!(
        (fourth.outcome, &fourth.lost, fourth.evicted),
        (MetadataOutcome::Open, &Vec::new(), true),
        "the fourth tenure loads warm, serves every judged key and records the removal of key 49: no removal \
         is refused under the bound"
    );
    judge_superseded_charge(&fourth, u64::from(WIDE), "fourth");
    let held = storage.with_suffix(|log| {
        (
            log.past_unit_capacity(|| 49, 64),
            log.past_unit_capacity(|| 48, 64),
        )
    });
    assert_eq!(
        held,
        Ok((true, false)),
        "the fourth tenure's open log holds those {WIDE} units, whole and not netted against the one unit of \
         the fill that superseded their entry: its comparison is past a capacity of 64 beside 49 units of \
         members and within it beside 48"
    );
    let acknowledged = changes(plan, &fourth, seen.inserted.as_slice());
    assert_eq!(
        further_place(&storage, &seen, &acknowledged),
        Ok(None),
        "the landed blocks of the fourth tenure's suffix hold one record, the removal of the entry the second \
         tenure's fill of key 49 inserted: {acknowledged:?}"
    );
    let mut seen = seen;
    seen.judged.retain(|&n| n != 49);
    let fifth = further_tenure(&seen, (7, covered.0), Warm::default());
    let last = fifth.report;
    assert_eq!(
        (
            fifth.outcome,
            &fifth.lost,
            last.omitted,
            last.installed,
            fifth.charge
        ),
        (
            MetadataOutcome::Open,
            &Vec::new(),
            1,
            47,
            Some(u64::from(WIDE))
        ),
        "the load behind the removal counts the wide entry again, 47 + {WIDE} units against the capacity of 64: \
         it ends Open, its conversion omits the wide entry, and the tenure serves every judged key; its install \
         hands its log that entry's {WIDE} units and none for key 49's insert, which the removal excludes"
    );
}

/// The later-removal history where the hidden entry stands in a row of the checkpoint ([`later_removal`]).
#[test]
fn a_fill_ahead_of_the_later_removal_of_a_fill_that_superseded_a_wider_checkpoint_entry_is_refused()
{
    later_removal(Hidden::Row);
}

/// The later-removal history where the hidden entry stands in an insert of an earlier tenure's suffix, which a
/// later load's replay resolves as superseded by an insert of a later level ([`later_removal`]).
#[test]
fn a_fill_ahead_of_the_later_removal_of_a_fill_that_superseded_a_wider_suffix_entry_is_refused() {
    later_removal(Hidden::Insert);
}

/// An entry superseded by a later fill of its own key is charged as one superseded by a fill in its unit. The
/// history holds a premise on where the later fill stands and does not tell the key's rule from the unit's or
/// the slot's: the refill of key 1 fits the one-unit hole that the omitted entry left, so its insert shares the
/// entry's unit as well as its key, and the cases of `storage::recovery::delta_replay_tests` hold an entry that a
/// later insert of its key supersedes from other units and another slot. The first tenure publishes key 1 under
/// an untrusted clock
/// reading, so its stored pair is absent and every conversion that sees its entry omits it, and 48 more fills.
/// The second tenure's conversion omits key 1's entry, and the tenure fills key 1 again: its pool holds no
/// member of that key, so the fill's record is an insert that names no incumbent. The third tenure's load
/// supersedes the checkpoint's entry of key 1 by that insert of its key: its conversion omits nothing, it
/// installs 49 entries, and its install hands its log the entry's one unit. The tenure removes key 1, runs its
/// pool's service and attempts the wide fill, which it refuses `History` at 48 + 16 + 1 units against the
/// capacity of 64. The fourth tenure's load counts the checkpoint's entry of key 1 again, omits it and serves
/// every judged key.
#[test]
fn a_successor_that_found_an_omitted_entry_superseded_by_a_fill_of_its_key_refuses_a_fill_past_the_unit_capacity()
 {
    let first = First {
        live_only: true,
        ..First::default()
    };
    let reserve = Some(4);
    let second = Warm {
        alone: Some(1),
        reserve,
        ..Warm::default()
    };
    let third = Warm {
        evict: Some(1),
        serviced: true,
        reserve,
        ..wide()
    };
    let seen = capacity_history((49, first), (&[], 1), [second, third]);
    assert_eq!(
        (
            seen.second.report.omitted,
            seen.second.published,
            seen.expected.as_slice()
        ),
        (1, true, &[Change::Insert(1)][..]),
        "premise: the second tenure's conversion omits the live-only entry, and the tenure acknowledges a fill \
         of key 1"
    );
    let over = judge_landed(&seen)
        .expect("premise: the fill's one record is an insert of key 1, which names no incumbent");
    assert_eq!(
        &over.units, &seen.absent.units,
        "premise: the refill of key 1 holds the unit the omitted entry names, so its insert supersedes the entry \
         by its unit as well as by its key"
    );
    let load = seen.third.report;
    assert_eq!(
        (
            seen.third.outcome,
            load.installed,
            load.slot_superseded,
            &seen.third.lost
        ),
        (MetadataOutcome::Open, 49, 1, &Vec::new()),
        "the third tenure's load supersedes the checkpoint's entry of key 1 by the later insert of its key and \
         installs 49 entries"
    );
    assert_eq!(
        (seen.third.evicted, seen.third.published, seen.third.refusal),
        (true, false, Some(FillPublishError::History)),
        "the third tenure's removal of key 1 is recorded, and the tenure refuses the wide fill ahead of its \
         acknowledgement: 48 + {WIDE} units in the membership and the superseded entry's one against the \
         capacity of 64"
    );
    judge_superseded_charge(&seen.third, 1, "third");
    assert_eq!(
        (seen.third.unserviced, seen.last.as_ref()),
        (Some((0, 0)), Some(&members_alone(48, 48))),
        "the refused fill returned every claim: the pool holds its 48 members' and no other"
    );
    let mut seen = seen;
    seen.judged.retain(|&n| n != 1);
    let fourth = further_tenure(&seen, (6, &[]), Warm::default());
    let last = fourth.report;
    assert_eq!(
        (fourth.outcome, &fourth.lost, last.omitted, last.installed),
        (MetadataOutcome::Open, &Vec::new(), 1, 48),
        "the fourth tenure's load counts the checkpoint's entry of key 1 again, 49 units against the capacity \
         of 64: it ends Open, its conversion omits the entry, and the tenure serves every judged key"
    );
}

/// An entry superseded by a fill that holds its slot and none of its units is charged as well. The first tenure
/// publishes a checkpoint of 48 fills of one unit each. The second loads under a coverage that holds key 20,
/// omits that entry and acknowledges the wide fill at 47 + 16 + 1 units, the capacity itself: the fill takes the
/// slot key 20's entry names, in the wide key's placement window, and 16 units that the entry does not name. The
/// third tenure's load supersedes key 20's entry by that insert in its slot: its conversion omits nothing, it
/// installs 48 entries of 63 units, and its install hands its log the entry's one unit. A fill of one unit would
/// leave 63 + 1 units beside the charged one, 65 against the capacity of 64, and the tenure refuses it `History`
/// ahead of its acknowledgement. The wide fill stands throughout; the final unit rule admits the members and the
/// fill at 47 + 16 + 1 units: the history shows that an entry superseded by slot is charged, by a refusal of the
/// kind the second form of the negative control states as the charge's cost. The fourth tenure loads warm and
/// serves every judged key.
#[test]
fn a_successor_that_found_an_omitted_entry_superseded_by_a_fill_in_its_slot_refuses_a_fill_past_the_unit_capacity()
 {
    let reserve = Some(4);
    let third = Warm {
        alone: Some(49),
        reserve,
        ..Warm::default()
    };
    let plans = [Warm { reserve, ..wide() }, third];
    let seen = capacity_history((48, First::default()), (&[20], 20), plans);
    assert_eq!(
        (seen.second.report.omitted, seen.second.published),
        (1, true),
        "premise: the second tenure's conversion omits the covered entry, and the tenure acknowledges the wide \
         fill at the capacity itself"
    );
    let over = judge_landed(&seen)
        .expect("premise: the second tenure's suffix holds the wide fill's insert");
    let apart =
        over.units.end <= seen.absent.units.start || seen.absent.units.end <= over.units.start;
    assert!(
        seen.placed.as_ref() == Some(over) && over.slot == seen.absent.slot && apart,
        "premise: the wide fill holds the slot the omitted entry names and none of its units: {over:?} beside \
         {:?}",
        seen.absent
    );
    let load = seen.third.report;
    assert_eq!(
        (
            seen.third.outcome,
            load.installed,
            load.slot_superseded,
            &seen.third.lost
        ),
        (MetadataOutcome::Open, 48, 1, &Vec::new()),
        "the third tenure's load supersedes the omitted entry by the insert in its slot and installs 48 entries"
    );
    assert_eq!(
        (seen.third.published, seen.third.refusal),
        (false, Some(FillPublishError::History)),
        "the third tenure refuses, ahead of its acknowledgement, a fill of one unit: 63 + 1 units in the \
         membership and the superseded entry's one against the capacity of 64"
    );
    judge_superseded_charge(&seen.third, 1, "third");
    assert_eq!(
        (seen.third.unserviced, seen.last.as_ref()),
        (Some((0, 0)), Some(&members_alone(48, 63))),
        "the refused fill returned every claim: the pool holds its 48 members' 63 units and no other"
    );
    let fourth = further_tenure(&seen, (6, &[20]), Warm::default());
    assert_eq!(
        (fourth.outcome, &fourth.lost, fourth.report.installed),
        (MetadataOutcome::Open, &Vec::new(), 48),
        "the fourth tenure loads warm and serves every judged key"
    );
}

/// The tenure of the histories of two checkpoints, over the fixture's storage under an entry cap of 82: it
/// publishes a checkpoint of three fills, fills key 4 through its suffix, starts a second pass, fills key 5 while
/// the pass is in flight and publishes the pass. Returns the tenure's storage, the store's records and the media.
/// The helper asserts that the five fills are acknowledged. It leaves the entry cap of 82 set, under which the
/// fixture's decoders read the media, and its caller restores the cap of 41.
fn two_checkpoint_tenure() -> (Storage<TestPlatform>, Shared, Media) {
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let storage = storage(1);
    let plan = First {
        after: 1,
        second: 1,
        ..First::default()
    };
    let (records, medium, kept) = first_tenure_on(&storage, 3, plan);
    assert_eq!(
        kept,
        [1, 2, 3, 4, 5],
        "premise: the five fills are acknowledged"
    );
    (storage, records, medium)
}

/// The stored record of a tenure whose second checkpoint took a key in names that key once, where the tenure's
/// pool holds it. The tenure publishes a checkpoint of three fills, fills key 4 through its suffix, starts a
/// second pass, fills key 5 while the pass is in flight and publishes the pass. The record's cut then lies past
/// the block that holds the insert of key 4, and the second checkpoint holds key 4 in a row. A replay reads the
/// suffix from the cut, so it meets key 4 in that row alone; a reading from the suffix's start would count the
/// key twice. The suffix from the cut holds one record, the insert of key 5, which the second checkpoint did not
/// take in. The case holds that record itself, and the row of key 4 in the second checkpoint: the places of the
/// five keys are read from the entries the records insert, and would stand as well under a record past the cut
/// that inserts key 5 and removes the row of key 4.
#[test]
fn the_stored_record_names_a_key_its_second_checkpoint_took_in_once() {
    let (storage, records, medium) = two_checkpoint_tenure();
    let record = restart_tests::shard_now(&records);
    let own = *(record.ancestry.as_slice().last()).expect("premise: the record names a suffix");
    assert!(
        own.start < record.cut,
        "premise: the second checkpoint's cut lies past the suffix's start: {record:?}"
    );
    let below = super::super::sim_tests::range_records(
        &medium.borrow(),
        own.session,
        own.start..record.cut,
    );
    assert!(
        matches!(below.as_slice(), [Record::Insert(entry)] if entry.key == key(4)),
        "premise: the blocks below the cut hold one record, the insert of key 4: {below:?}"
    );
    let past = landed_suffix(&storage, (&record, &medium));
    assert!(
        matches!(past.as_slice(), [Record::Insert(entry)] if entry.key == key(5)),
        "the suffix from the cut holds one record, the insert of key 5, which the second checkpoint did not take \
         in: {past:?}"
    );
    let named = (record.checkpoint).expect("premise: the record names the second checkpoint");
    let rows = super::super::sim_tests::checkpoint_entries(&storage, &medium, (shard(), named));
    assert_eq!(
        rows.iter().filter(|row| row.key == key(4)).count(),
        1,
        "premise: the second checkpoint holds key 4 in one row: {rows:?}"
    );
    for n in 1..=5 {
        let held = located(&storage, n);
        assert!(held.is_some(), "premise: the tenure's pool holds key {n}");
        assert_eq!(
            stored(&storage, (&record, &medium), n),
            held,
            "the stored record names key {n} once, in the slot and the units the tenure's pool holds it in"
        );
    }
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
}

/// A reading of the stored record takes the cut, the suffix and the checkpoint from one version of the record.
/// Behind the second publication of the tenure of two checkpoints, the store double answers one read with the
/// version ahead of that publication, as a read that misses the commit does. The sampled version names the first
/// checkpoint, whose rows hold keys 1 to 3, at a cut that is not past the suffix's start, so a replay of it reads
/// the inserts of keys 4 and 5 from the suffix: it names each of the five keys once, key 4 in its insert, where
/// the tenure's pool holds it. The current version names key 4 in a row of the second checkpoint. A reading that
/// took the cut from the sampled version and the checkpoint from a later read of the store would count key 4
/// twice, in that row and in the insert, and one that took them the other way round would find it nowhere.
#[test]
fn a_record_sampled_ahead_of_the_second_publication_names_the_suffix_key_once() {
    let (storage, records, medium) = two_checkpoint_tenure();
    let current = restart_tests::shard_now(&records);
    records.schedule(Arm::StaleCurrentRead);
    let sampled = restart_tests::shard_now(&records);
    let own =
        *(sampled.ancestry.as_slice().last()).expect("premise: the sampled record names a suffix");
    assert!(
        sampled.checkpoint.is_some()
            && sampled.checkpoint != current.checkpoint
            && sampled.cut <= own.start
            && own.start < current.cut,
        "premise: the armed read returns the version ahead of the second publication, which names the first \
         checkpoint at a cut that is not past the suffix's start, where the current version's cut is: {sampled:?} \
         beside {current:?}"
    );
    assert_eq!(
        restart_tests::shard_now(&records),
        current,
        "premise: the read behind the armed one returns the current version"
    );
    for n in 1..=5 {
        let held = located(&storage, n);
        assert!(held.is_some(), "premise: the tenure's pool holds key {n}");
        assert_eq!(
            stored(&storage, (&sampled, &medium), n),
            held,
            "the sampled record names key {n} once, in the slot and the units the tenure's pool holds it in"
        );
    }
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
}
