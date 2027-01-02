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
//!   slots, misreads that block, restores 40 entries and fills one new key into its one free slot. The second
//!   tenure acknowledges the new fill in a different unit from the fill recorded in the misread block. The third
//!   tenure's load stops the first tenure's suffix at its certified end and serves every judged key.
//! - With tenures of 64, 41 and 41 slots, the second tenure misreads the same block and leaves the first tenure's
//!   publication in place. The third tenure's load reads that block and refuses `StaleWrite`. That history is a
//!   known defect: its test expects the retention assertion to fail when the third tenure's load returns
//!   `StaleWrite`.
//! - A successor of fewer slots over a wider writer's history, with no fault: a writer of 64 slots under an entry cap
//!   of 82 records a key in a slot past 40, in its checkpoint or through its suffix, and a successor of 41 slots
//!   refuses the load, `Slot` for the checkpoint and `StaleWrite` for the suffix.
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
//! the version a read sampled ahead of the second publication as in the current one.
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

use super::super::sim_tests::{placed, prefix, storage, storage_changed, storage_of};
use super::super::tests::{live, replayed, resident, tick, units};
use crate::failover::records::{Layout, NamedCheckpoint, ShardRecord, UNIT_ENTRIES, VolumeRecord};
use crate::failover::restart::tests as restart_tests;
use crate::failover::retire::Target as Own;
use crate::failover::takeover::tests::{c_host, with_c};
use crate::storage::checkpoint::tests::{open_loaded, open_suffix, suffix_step};
use crate::storage::checkpoint::{
    Checkpoint, PossiblyNamed, StagedCheckpoint, SuffixBounds, SuffixLimits, WriteRefused, publish,
};
use crate::storage::device::sim::{Fault, SimControl, Stage};
use crate::storage::device::sim::{Media, media};
use crate::storage::ledger::EngineBudget;
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::portable::scripted::{ScriptedClock, TEST_EARLIEST};
use crate::storage::publication_tests::{publish as fill, reserved};
use crate::storage::publish_tests::key;
use crate::storage::record::{Crc32c, RecordIdentity, claim_header};
use crate::storage::recovery::LSN_SHIFT;
use crate::storage::recovery::capture_tests::{drain, finish};
use crate::storage::recovery::delta::Record;
use crate::storage::recovery::delta_replay_tests::with_open_tail;
use crate::storage::recovery::{session_at, session_over};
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
    ReadStatus, RetireOutcome, ServingAuthority, Storage, SuffixShort, WarmSource, WorkBudget,
};

thread_local! {
    /// The entry cap of the layout of the history that runs: 41 unless a test sets another.
    pub(super) static ENTRIES: std::cell::Cell<u32> = const { std::cell::Cell::new(UNIT_ENTRIES as u32) };
    static UNTRUSTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static READING: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new(FIXTURE_READING) };
}

/// The records layout of the volume: three checkpoint slots over the fixture's prefix, each of the units its entry
/// cap needs, so under the cap of 41 a slot holds the entries of one data unit; the rest of the prefix is the delta
/// region.
pub(super) fn layout() -> Layout {
    let entries = ENTRIES.with(std::cell::Cell::get);
    Layout {
        units: prefix(),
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
        rest_ns: 50_000_000,
    },
    step: 8,
    margin: 5,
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

/// The key of the wide fill. The fixture's `storage` and `storage_of` refuse its body at their body cap, no
/// history fills it on a storage with a sequence arena, and [`keys`] draws none of it. Its placement window holds
/// the slots of keys 20 and 37 and two slots that no fill of keys 1 to 49 takes, so the wide fill takes a slot
/// that no entry of those keys held where the load left out a key other than 20 and 37.
const WIDE_KEY: u8 = 62;

/// The units of the one extent the wide fill holds: its body of one unit less, with its header.
const WIDE: u32 = 16;

/// The fixture's storage, a pool of 65 payload units under a reserve of one, so a unit capacity of 64, under a body
/// cap of [`WIDE`] units, which admits the wide fill as one extent.
fn capacity_storage() -> Storage<TestPlatform> {
    storage_changed(|config| config.body_cap = WIDE as usize * crate::storage::IO_UNIT)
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
        Record::Remove { .. } | Record::Move(_) | Record::Short { .. } => None,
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
    let published = fill(storage, dev, &key(n), &body(n)).map(drop);
    for shard in 0..2 {
        storage
            .service_fills(
                crate::index::ShardIndex(shard),
                8,
                &mut WorkBudget::new(1 << 20),
            )
            .expect("premise: the fill tables are serviced");
    }
    published
}

/// Services both shards' fill tables of `storage`.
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

/// [`publish_pass_on`] for the volume and the control of `dev`.
pub(super) fn publish_pass<'s, S: Store, L: WatermarkLog>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    set: (&mut Client<S, L>, &mut PossiblyNamed),
    record: (&Read<ShardRecord>, Own, Option<NamedCheckpoint>),
    pass: (u64, u32),
) -> Read<ShardRecord> {
    publish_pass_on(storage, (&mut dev.volume, &dev.control), set, record, pass)
}

/// Publishes pass `counter` as a checkpoint of the tenure of `session` and `possible` over the record `read`, whose named
/// checkpoint is `known`: walks the pass, stages the checkpoint, writes and reads back each unit, publishes and
/// ends the pass. Returns the committed record. The volume stands over any disk, as a successor's volume over its
/// reserving driver does.
///
/// The helper stages its first unit write before any tick, so the caller settles the suffix first: while a sealed
/// or outstanding suffix block waits, the unit write refuses `Busy` and the helper panics at its premise. The
/// helper stages the checkpoint in the block form of the thread's device, so the volume's metadata area holds that
/// form; under another the unit write refuses.
pub(super) fn publish_pass_on<'s, D: crate::storage::device::Disk, S: Store, L: WatermarkLog>(
    storage: &'s Storage<TestPlatform>,
    (volume, control): (
        &mut crate::storage::Volume<'s, '_, TestPlatform, D>,
        &SimControl,
    ),
    (host, possible): (&mut Client<S, L>, &mut PossiblyNamed),
    (read, own, known): (&Read<ShardRecord>, Own, Option<NamedCheckpoint>),
    (session, counter): (u64, u32),
) -> Read<ShardRecord> {
    let entries = drain(storage);
    let pass = (session, counter, &entries[..]);
    publish_entries_on(
        storage,
        (volume, control),
        (host, possible),
        (read, own, known),
        pass,
    )
}

pub(super) fn publish_entries_on<'s, D: crate::storage::device::Disk, S: Store, L: WatermarkLog>(
    storage: &'s Storage<TestPlatform>,
    (volume, control): (
        &mut crate::storage::Volume<'s, '_, TestPlatform, D>,
        &SimControl,
    ),
    (host, possible): (&mut Client<S, L>, &mut PossiblyNamed),
    (read, own, known): (&Read<ShardRecord>, Own, Option<NamedCheckpoint>),
    (session, counter, entries): (u64, u32, &[crate::storage::CaptureEntry]),
) -> Read<ShardRecord> {
    let shard = shard();
    let proof = storage
        .cut_intact((shard, session), counter)
        .expect("premise: the pass is publishable");
    let checkpoint = Checkpoint {
        shard,
        session,
        capture: counter,
    };
    let mut stage = StagedCheckpoint::new(
        (
            Crc32c::detect(),
            crate::storage::volume_fixture::block_write(),
        ),
        possible,
        (checkpoint, entries),
        &EngineBudget::unlimited(),
    )
    .expect("premise: the checkpoint stages");
    for unit in 0..stage.units().len() as u32 {
        volume
            .stage_unit_write(possible, &mut stage, unit)
            .expect("premise: the unit write stages");
        let done = (0..64).find_map(|_| {
            tick(volume, control);
            volume.take_unit()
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
        volume
            .stage_unit_read(possible, (slot, unit))
            .expect("premise: the read-back stages");
        let done = (0..64).find_map(|_| {
            tick(volume, control);
            volume.take_unit_for(&mut stage)
        });
        assert_eq!(
            done,
            Some(UnitDone::Read {
                slot,
                unit,
                count: 1
            }),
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
    /// While the first capture pass is in flight, the tenure acknowledges fills for this many keys following
    /// `before`. Their insertions are unrecorded and release the pass, so the tenure ends it and publishes a
    /// replacement pass, whose checkpoint holds them.
    unrecorded: u8,
    /// The tenure invalidates this key once its suffix is open.
    removed: Option<u8>,
    evicts: bool,
    /// Through its open suffix, the tenure attempts fills for this many keys following `before`. The first
    /// `min(after, unrecorded)` attempts replace keys filled during the first pass.
    after: u8,
    /// The tenure starts a second capture pass, attempts fills for this many keys following every earlier key
    /// while the pass is in flight, and publishes the pass. Its checkpoint holds every member at its cut.
    second: u8,
}

/// The key of the fill a first tenure with a [`hole`](First::hole) reserves and never publishes.
const HELD: u8 = 51;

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
/// or its replacement, as its first checkpoint under [`layout`]. It reads no other field of `plan`.
pub(super) fn first_publish<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a crate::storage::device::BufferArena<TestPlatform>,
    medium: &Media,
    (before, plan): (u8, First),
) -> Published<'s, 'a> {
    let session = session_at(3, 3).get();
    let authority = ServingAuthority::fixture_under(session_over(restart_tests::shard_record(3)))
        .laid_out(layout());
    let clock = match UNTRUSTED.with(std::cell::Cell::get) {
        true => ScriptedClock::untrusted(),
        false => ScriptedClock::trusted(),
    };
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
        assert!(
            acknowledged(storage, &mut dev, n),
            "premise: the fill of key {n} before the checkpoint is acknowledged"
        );
        kept.push(n);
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
    if plan.evicts {
        let (evicted, _) = evicted_one(storage, &mut dev, &kept);
        kept.retain(|&k| k != evicted);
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

/// What a warm tenure does: the fault of its load, and its steps once the load ended `Open` and its keys were read.
#[derive(Clone, Copy, Default)]
struct Warm {
    /// The storage [`warm_tenure`] builds. `Some((slots, limits))` gives the pool `slots` slots and limits shard
    /// `i` to `limits[i]` keys. `None` selects 64 slots and a limit of 61 keys per shard.
    /// [`warm_tenure_on`] uses the storage its caller supplies.
    slots: Option<(usize, [usize; 2])>,
    /// The warm load misreads this many blocks from the first block of the first tenure's suffix.
    /// `Fault::CorruptSuccess` applies to both reads of each selected block, so each command reports success with
    /// other bytes and the media keep the written bytes.
    misread: u32,
    early: Option<(u8, Then)>,
    /// The tenure publishes a checkpoint of its membership and runs one store step of its suffix.
    checkpoint: bool,
    /// One suffix store step uses the first tenure's starting read and refuses `Tenure`.
    foreign_step: bool,
    /// The tenure invalidates this key.
    remove: Option<u8>,
    /// The tenure attempts the fill of this key at version 1, alone. Its coverage holds version 0 of the key, so
    /// the fill's record is an insert of the key of an entry the load left out.
    later: Option<u8>,
    /// The tenure removes this key by `Storage::remove`, a recorded REMOVE that no coverage holds, lets the record
    /// land, runs one store step of its suffix, certifies its volume to that step's record as the host's duties
    /// do, and services its pool, so that the removed member's slot and units return.
    removes: Option<u8>,
    /// The tenure attempts the fill of the first key while a fill of the second is reserved and never published,
    /// so the attempted fill takes a slot and a unit the load left free other than the lowest.
    fill: Option<(u8, u8)>,
    /// The tenure attempts the fill of this key with no other fill held, after `fill`.
    alone: Option<u8>,
    /// The suffix damage holes the tenure's load reports.
    damaged: u32,
    /// [`warm_tenure`] builds the storage with a sequence arena of `sequence_storage`, whose pool is fixed, in place
    /// of the fixture's storage; a plan that sets it names no `slots`. Like `slots`, the field chooses the storage
    /// in `warm_tenure` alone.
    arena: bool,
}

/// How a warm tenure ended: the outcome of its load; the loss record of its report, whose counts include the
/// entries the load installed; the keys of the caller's list that the tenure does not serve with the bytes their
/// fills published; those of them that no lookup found; and whether its invalidation removed an entry and its
/// fill was acknowledged. The two lists of keys are the tenure's own lookups, and the report counts neither.
#[derive(Debug)]
struct Tenure {
    outcome: MetadataOutcome,
    report: crate::storage::volume::report::WarmReport,
    lost: Vec<u8>,
    missing: Vec<u8>,
    refused: Vec<(u8, ReadStatus, usize)>,
    removed: bool,
    published: bool,
    acknowledged: Vec<u8>,
    early: Option<Option<FillReserveError>>,
    /// The read commands the tenure's device accepted until its load ended, each listed once as its first device
    /// unit and its count of units.
    reads: Vec<(u32, u32)>,
}

impl Tenure {
    fn reads_of(&self, unit: u32) -> usize {
        let covers = |(start, units): &&(u32, u32)| *start <= unit && unit - start < *units;
        self.reads.iter().filter(covers).count()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Then {
    EndTheTenure,
    OpenTheSuffix,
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
    let mut authority =
        ServingAuthority::fixture_under(session_over(restart_tests::shard_record(e)));
    authority.warm =
        WarmSource::new(read.value(), layout(), authority.session(), &coverage).map(Box::new);
    assert!(
        authority.warm.is_some(),
        "premise: the record mints a warm source"
    );
    let buffers = arena_with(4, 9);
    let (clock, readings) = ScriptedClock::with_script();
    let (earliest, latest) = READING.with(std::cell::Cell::get);
    readings.trusted(earliest, latest);
    let (mut volume, control) = attach_under_clock(storage, &buffers, medium, authority, clock)
        .expect("premise: the warm attach");
    let misread: Vec<u32> = (first_block()..first_block() + plan.misread).collect();
    let mut faulted: Vec<u32> = Vec::new();
    // A read command stands in the ready set from the poll that submits it to the tick that executes it, so the
    // map, keyed by the device's acceptance ordinal, holds each read command of the load once.
    let mut reads = std::collections::BTreeMap::new();
    for _ in 0..1024 {
        if !volume.readiness().initializing() {
            break;
        }
        let ready = control.ready(Stage::Execute);
        for (candidate, token) in control.candidates(Stage::Execute).iter().zip(ready) {
            // A candidate's bytes hold the acceptance ordinal, the operation, which is 0 for a read, the count of
            // 512-byte blocks and the first unit.
            let bytes = candidate.0;
            if bytes[10] != 0 {
                continue;
            }
            let ordinal = u64::from_be_bytes(bytes[2..10].try_into().expect("eight bytes"));
            let units = u32::from(u16::from_be_bytes([bytes[11], bytes[12]])) / 8;
            let start = u32::from_be_bytes([0, bytes[13], bytes[14], bytes[15]]);
            reads.insert(ordinal, (start, units));
            let covered = |unit: &u32| start <= *unit && *unit < start + units;
            if misread.iter().any(covered)
                && control.try_fault(token, Fault::CorruptSuccess).is_ok()
            {
                faulted.extend(misread.iter().copied().filter(covered));
            }
        }
        tick(&mut volume, &control);
    }
    assert_eq!(
        reads.len(),
        control.accepted(crate::storage::device::Operation::Read),
        "premise: the ready sets showed every read command the device accepted until the load ended"
    );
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
        lost: keys.to_vec(),
        missing: keys.to_vec(),
        refused: Vec::new(),
        removed: false,
        published: false,
        acknowledged: Vec::new(),
        early: None,
        reads: reads.into_values().collect(),
    };
    if outcome != MetadataOutcome::Open {
        return tenure;
    }
    match plan.early {
        Some(_) => replayed(storage, &mut volume),
        None => live(storage, &mut volume),
    }
    let mut reader = storage.register().expect("premise: a reader registers");
    tenure.lost.clear();
    tenure.missing.clear();
    for &n in keys {
        let expected: Vec<u8> = key(n)[..4].iter().chain(&body(n)).copied().collect();
        let served = match lookup(&mut reader, &key(n), 4) {
            Ok(lease) => {
                let delivered = read_back(&mut volume, &control, &lease);
                if delivered.status != ReadStatus::Complete {
                    let short = (n, delivered.status, delivered.bytes.len());
                    tenure.refused.push(short);
                }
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
    let mut dev = Device { volume, control };
    let opens = plan.early.is_some_and(|(n, then)| {
        tenure.early = Some(reserved(storage, &key(n), &body(n)).map(drop).err());
        then == Then::OpenTheSuffix
    });
    let idle = plan.remove.is_none() && plan.fill.is_none() && plan.alone.is_none();
    let idle = idle && plan.later.is_none() && plan.removes.is_none();
    if !plan.checkpoint && !plan.foreign_step && idle && !opens {
        return tenure;
    }
    let named = (read.value().checkpoint).expect("premise: the record names a checkpoint");
    let ends = (dev.volume.certified()).expect("premise: the attach committed");
    let session = dev.volume.authority.session().get();
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named));
    let own = Own::of(read.value());
    let (read, opened) = open_loaded(
        &mut host,
        &mut possible,
        (read, own),
        (storage, &ends),
        BOUNDS,
    )
    .0
    .expect("premise: the successor's suffix is recorded");
    assert!(opened, "premise: the successor's suffix log opens");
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
        let (stepped, _) = suffix_step(&mut host, &mut possible, (committed, own), storage, BOUNDS);
        stepped.expect("premise: the suffix's store step");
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
        let (stepped, _) = suffix_step(&mut host, &mut possible, (foreign, own), storage, BOUNDS);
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
    if let Some(n) = plan.later {
        use crate::storage::publication_tests::DEADLINE;
        use crate::storage::publish_tests::{TRIES, budget};
        let later = body(n);
        let version = crate::storage::CacheVersion(1);
        let reserved =
            crate::storage::writable_tests::reserve_at(storage, &key(n), version, 4, later.len());
        let mut fill = reserved.expect("premise: the later version of the key reserves");
        let payload: Vec<u8> = key(n)[..4].iter().chain(&later).copied().collect();
        dev.fill(&mut fill, &payload);
        let published = fill
            .publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())
            .map(drop);
        serviced(storage);
        if published.is_ok() {
            tenure.acknowledged.push(n);
        }
        landed(storage, &mut dev);
    }
    if let Some(n) = plan.removes {
        use crate::storage::publish_tests::{TRIES, budget};
        let id = {
            let mut reader = storage.register().expect("premise: a reader registers");
            let lease = lookup(&mut reader, &key(n), 4)
                .expect("premise: the key the tenure removes is resident");
            lease.id()
        };
        tenure.removed =
            storage.remove(&key(n), id, TRIES, &mut budget()) == Ok(RetireOutcome::Recorded);
        landed(storage, &mut dev);
        let (stepped, _) = suffix_step(&mut host, &mut possible, (read, own), storage, BOUNDS);
        let stepped = stepped.expect("premise: the suffix's store step behind the removal");
        let certain = crate::storage::checkpoint::certain_end(stepped.value(), session);
        dev.volume.certify_to(certain);
        serviced(storage);
        crate::storage::publication_tests::drain(storage);
    }
    if let Some((new, held)) = plan.fill {
        let unpublished =
            reserved(storage, &key(held), &body(held)).expect("premise: the held fill reserves");
        if acknowledged(storage, &mut dev, new) {
            tenure.acknowledged.push(new);
        }
        drop(unpublished);
        landed(storage, &mut dev);
    }
    if let Some(n) = plan.alone {
        if acknowledged(storage, &mut dev, n) {
            tenure.acknowledged.push(n);
        }
        landed(storage, &mut dev);
    }
    tenure.published = !tenure.acknowledged.is_empty();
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
    let authority = ServingAuthority::fixture_under(session_over(restart_tests::shard_record(3)))
        .laid_out(layout());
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
    let authority = ServingAuthority::fixture_under(session_over(restart_tests::shard_record(3)))
        .laid_out(layout());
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
        (
            true,
            Err(FillPublishError::History(SuffixShort::Unopened)),
            true,
            Ok(())
        ),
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
/// load ends the predecessor's suffix at its certified end.
#[test]
fn every_fill_a_successor_acknowledges_behind_a_misread_suffix_block_is_served_after_host_loss() {
    let cap = layout().entries as u8;
    let plan = Warm {
        fill: NEW,
        ..Warm::default()
    };
    let (judged, third) = misread_successor(cap - 1, None, plan);
    let Tenure { outcome, lost, .. } = &third;
    assert!(
        *outcome == MetadataOutcome::Open && lost.is_empty(),
        "a retained entry outside every damage set was lost on host loss: under an entry cap of {cap} the second \
         tenure's load misread the one suffix block of its predecessor and reported no damage; of the {} keys that \
         block does not hold, which a tenure acknowledged and none removed, the third tenure's warm load, with no \
         fault, ended {outcome:?} and keys {lost:?} do not serve their bytes",
        judged.len()
    );
    assert_eq!(
        third.reads_of(first_block()),
        0,
        "behind a second tenure that recorded its suffix, the third tenure's load reads the unit of the misread \
         block: {:?}",
        third.reads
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
        (third.outcome, &third.lost),
        (MetadataOutcome::Open, &Vec::new())
    );
    assert_eq!(
        third.reads_of(first_block()),
        1,
        "behind a second tenure that recorded no suffix, the third tenure's load, which meets no fault, reads the \
         unit of the misread block once: {:?}",
        third.reads
    );
}

struct Early {
    second: Tenure,
    third: Tenure,
    behind_first: Option<RecordIdentity>,
    behind_second: Option<RecordIdentity>,
}

fn header_on(
    storage: &Storage<TestPlatform>,
    medium: &Media,
    held: &Located,
) -> Option<RecordIdentity> {
    use crate::storage::IO_UNIT;
    let media = medium.borrow();
    let extent = held.units.start as usize * IO_UNIT..held.units.end as usize * IO_UNIT;
    let claimed = claim_header(Crc32c::detect(), &storage.record, &media[extent]);
    claimed.ok().map(|claimed| claimed.identity)
}

fn fill_ahead_of_the_open(new: u8, then: Then) -> Early {
    let before = layout().entries as u8 - 1;
    let dropped = before + 1;
    let first = storage(1);
    let plan = First {
        after: 1,
        ..First::default()
    };
    let (records, medium, kept) = first_tenure_on(&first, before, plan);
    assert!(
        kept.contains(&dropped),
        "premise: the first tenure's fill through its suffix is acknowledged"
    );
    let held = located(&first, dropped).expect("premise: the first tenure holds its suffix fill");
    let behind_first = header_on(&first, &medium, &held);
    let judged: Vec<u8> = (1..=before).collect();
    let plan = Warm {
        misread: 1,
        early: Some((new, then)),
        ..Warm::default()
    };
    let second = warm_tenure(&records, &medium, (4, &[]), &judged, plan);
    let behind_second = header_on(&first, &medium, &held);
    let mut asked: Vec<u8> = (1..=dropped).collect();
    asked.extend((new != dropped).then_some(new));
    let third = warm_tenure(&records, &medium, (5, &[]), &asked, Warm::default());
    Early {
        second,
        third,
        behind_first,
        behind_second,
    }
}

const EARLY: u8 = 50;

#[test]
fn a_fill_ahead_of_the_open_is_refused_its_reservation_and_the_dropped_entry_s_unit_keeps_its_record()
 {
    let cap = layout().entries as u8;
    let (before, dropped) = (cap - 1, cap);
    let first_session = session_at(3, 3).get();
    let arms = [(EARLY, vec![EARLY]), (dropped, Vec::new())];
    for (new, missing) in arms {
        let Early {
            second,
            third,
            behind_first,
            behind_second,
        } = fill_ahead_of_the_open(new, Then::EndTheTenure);
        assert_eq!(
            (
                second.outcome,
                &second.lost,
                second.report.installed,
                second.report.suffix_tails
            ),
            (MetadataOutcome::Open, &Vec::new(), u64::from(before), 1),
            "premise, key {new}: the second load takes the misread block for the tail, restores the \
             checkpoint's entries and serves them"
        );
        assert_eq!(
            second.early,
            Some(Some(FillReserveError::Bootstrapping)),
            "key {new}: the fill ahead of the open is refused at its reservation"
        );
        let named =
            |header: Option<RecordIdentity>| header.map(|header| (header.key, header.session));
        assert_eq!(
            [named(behind_first), named(behind_second)],
            [Some((key(dropped), first_session)); 2],
            "key {new}: the record on the dropped entry's unit is the first tenure's behind the first \
             tenure and behind the second"
        );
        assert_eq!(
            (
                third.outcome,
                third.report.suffix_closed,
                third.report.installed
            ),
            (MetadataOutcome::Open, 0, u64::from(cap)),
            "key {new}: the third load closes no suffix, applies the block and installs the dropped entry"
        );
        assert_eq!(
            (&third.lost, &third.missing, third.refused.len()),
            (&missing, &missing, 0),
            "key {new}: the dropped entry serves its bytes, the refused fill's key answers missing where \
             it is another key, and every other object serves its bytes"
        );
    }
}

#[test]
fn control_a_suffix_opened_behind_the_refused_fill_closes_the_predecessor_s_and_the_dropped_entry_stays_out()
 {
    let cap = layout().entries as u8;
    let (before, dropped) = (cap - 1, cap);
    let Early { second, third, .. } = fill_ahead_of_the_open(EARLY, Then::OpenTheSuffix);
    assert_eq!(
        second.early,
        Some(Some(FillReserveError::Bootstrapping)),
        "premise: the fill ahead of the open is refused at its reservation"
    );
    assert_eq!(
        (
            third.outcome,
            third.report.suffix_closed,
            third.report.installed
        ),
        (MetadataOutcome::Open, 1, u64::from(before)),
        "the third load closes the first tenure's suffix and installs the checkpoint's entries alone"
    );
    assert_eq!(
        (&third.lost, &third.missing, third.refused.len()),
        (&vec![dropped, EARLY], &vec![dropped, EARLY], 0),
        "the dropped entry's lookup and the refused fill's find no entry, and every other object serves its \
         bytes"
    );
}

#[test]
fn every_fill_a_successor_acknowledges_behind_a_misread_removal_is_served_after_host_loss() {
    let cap = layout().entries as u8;
    let plan = Warm {
        remove: Some(1),
        fill: NEW,
        ..Warm::default()
    };
    let (judged, third) = misread_successor(cap, Some(1), plan);
    let Tenure { outcome, lost, .. } = &third;
    assert!(
        *outcome == MetadataOutcome::Open && lost.is_empty(),
        "a retained entry outside every damage set was lost on host loss: under an entry cap of {cap} the second \
         tenure's load misread the two suffix blocks of its predecessor, which hold a removal and an insert, and \
         reported no damage; the tenure removed the key those blocks remove and filled at the count it restored; \
         of the {} keys those blocks do not hold, which a tenure acknowledged and none removed, the third \
         tenure's warm load, with no fault, ended {outcome:?} and keys {lost:?} do not serve their bytes",
        judged.len()
    );
    assert_eq!(
        (
            third.reads_of(first_block()),
            third.reads_of(first_block() + 1)
        ),
        (0, 0),
        "behind a second tenure that recorded its suffix, the third tenure's load reads the unit of a misread \
         block: {:?}",
        third.reads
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
    let authority = ServingAuthority::fixture_under(session_over(restart_tests::shard_record(3)))
        .laid_out(layout());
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
/// new key into its one free slot.
fn narrowed_successor(narrow: usize, fills: bool) -> Narrowed {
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
        slots: Some((narrow, [crate::index::shard_room(narrow, 2); 2])),
        misread: 1,
        alone: fills.then_some(keys.new),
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
    let plan = match fills {
        true => Warm::default(),
        false => Warm {
            slots: Some((narrow, [crate::index::shard_room(narrow, 2); 2])),
            damaged: 1,
            ..Warm::default()
        },
    };
    let third = warm_tenure(&records, &medium, (5, &[]), &judged, plan);
    Narrowed {
        keys,
        slot,
        published: second.published,
        judged,
        third,
    }
}

/// Tenures of 64, 41 and 64 slots under an entry cap of 41, where the second tenure misread the first tenure's
/// suffix block: the second tenure restores 40 checkpoint entries and acknowledges its fill.
#[test]
fn every_fill_a_successor_of_fewer_slots_acknowledges_behind_a_misread_suffix_block_is_served_after_host_loss()
 {
    let cap = layout().entries as usize;
    let Narrowed {
        keys,
        slot,
        published,
        judged,
        third: Tenure { outcome, lost, .. },
    } = narrowed_successor(cap, true);
    assert!(published, "the slot-count bound acknowledges the fill");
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

/// The three tenures use 64, 41, and 41 slots under an entry cap of 41. The second tenure misreads the first
/// tenure's suffix block and serves 40 checkpoint entries. The third tenure should serve every judged key.
#[test]
#[should_panic(expected = "a retained entry outside every damage set was lost on host loss")]
fn every_key_a_successor_of_fewer_slots_serves_behind_a_misread_suffix_block_is_served_after_host_loss()
 {
    let cap = layout().entries as usize;
    let Narrowed {
        keys,
        slot,
        published,
        judged,
        third:
            Tenure {
                outcome,
                lost,
                report,
                ..
            },
    } = narrowed_successor(cap, false);
    assert!(!published, "premise: the second tenure publishes nothing");
    assert_eq!(
        (outcome, report.cause),
        (
            MetadataOutcome::Unloadable(crate::storage::recovery::LoadRefusal::StaleWrite),
            Some(LoadCause::Limit)
        ),
        "premise: the third load refuses the misread block's insert of a slot past its pool"
    );
    assert!(
        outcome == MetadataOutcome::Open && lost.is_empty(),
        "a retained entry outside every damage set was lost on host loss: under an entry cap of {cap} the first \
         tenure of 64 slots recorded key {} in slot {slot}, the second tenure of {cap} slots misread that block, \
         reported no damage, served the {} judged keys and published nothing; the third tenure of {cap} slots, \
         with no fault, ended {outcome:?} and keys {lost:?} do not serve their bytes",
        keys.tail,
        judged.len()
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
    let authority = ServingAuthority::fixture_under(session_over(restart_tests::shard_record(3)))
        .laid_out(layout());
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
            (
                Crc32c::detect(),
                crate::storage::volume_fixture::block_write(),
            ),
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
    assert_eq!(
        fill,
        Err(crate::storage::FillPublishError::History(SuffixShort::Room))
    );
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
        slots: Some((narrow, [crate::index::shard_room(narrow, 2); 2])),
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

/// What a history of the unit capacity showed: where the first tenure's stored record places the key whose entry
/// the second tenure's load left out; the second tenure, the count of the records it appended to its suffix,
/// where its pool holds the key of the wide fill, and where the landed blocks of its suffix place that key, `Ok`
/// where they hold one record, the insert of that key, and the records they hold otherwise; the third tenure; the
/// keys whose version 0 the coverage of the second and the third load held; and the store's records and the media
/// they ran over.
struct Capacity {
    absent: Located,
    second: Tenure,
    recorded: u64,
    placed: Option<Located>,
    written: Result<Located, Vec<Record>>,
    third: Tenure,
    covered: Vec<u8>,
    records: Shared,
    medium: Media,
}

/// A planted defect of a history of the unit capacity, for a negative control: one write to the media behind the
/// second tenure, whose device is gone, with no device command.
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
/// the pool's 64 slots, so no bound on entries refuses a fill. The first tenure publishes a checkpoint of `before`
/// fills of one unit each and runs `first`. The second loads under a coverage that holds `covered`, misreads
/// `misread` blocks of the first tenure's suffix and attempts the wide fill, the one change it offers its suffix.
/// The third loads the same record under the same coverage and meets no fault. `absent` is the key whose entry the
/// second tenure's load leaves out, which the first tenure's stored record places in one unit: a row of its
/// checkpoint, or, where the second tenure's load misreads, the one insert of the first block of its suffix, the
/// block at the suffix's certified end, in the device unit the fault takes. The second tenure's load ends `Open`,
/// installs an entry for every other key the first tenure acknowledged, and the tenure serves each of them. The
/// store's coverage pages hold version 0 of each key of `covered` under the first tenure's fence, which the history
/// reads from the seeded page ahead of the second tenure, so a host that restarts over the store fences the
/// coverage the two loads ran under. `covered` holds no key or `absent` alone: one key saturates neither a stored
/// page nor the coverage of a load, so the pages and that coverage hold the same versions, and the history refuses
/// any other list. The second tenure publishes no checkpoint: behind it the record names the checkpoint it named
/// ahead of it, whose rows decode as they did and hold no row of the wide fill's key, so the wide fill stands in
/// the tenure's suffix alone and the third tenure's load reads the first tenure's checkpoint. With a `plant`, the
/// media gain a write the second tenure never made ([`Plant`]), behind that tenure and ahead of the readings of
/// its landed suffix and of the named checkpoint and of the third tenure's load.
fn capacity_history(
    (before, first): (u8, First),
    (covered, misread): (&[u8], u32),
    absent: u8,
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
    let removed = first.removed == Some(absent);
    assert!(
        kept.contains(&absent) || removed,
        "premise: the first tenure acknowledged the fill of key {absent}"
    );
    let mut judged: Vec<u8> = kept.into_iter().filter(|&n| n != absent).collect();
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
    if misread > 0 {
        let suffix =
            *(record.ancestry.as_slice().last()).expect("premise: the record names a suffix");
        let unit = first_block() as usize;
        let block = super::super::sim_tests::block_records_at(
            &medium.borrow(),
            unit,
            suffix.session,
            suffix.certified,
        );
        let names = match block.as_slice() {
            [Record::Insert(entry)] => !removed && entry.key == key(absent),
            [Record::Remove { identity, .. }] => removed && identity.key == key(absent),
            _ => false,
        };
        assert!(
            names,
            "premise: the device unit the second tenure's load misreads holds the block at the certified end of \
             the first tenure's suffix, whose one record is the insert of key {absent}, or its removal where the \
             first tenure removed it: {block:?}"
        );
    }
    let absent = stored(&storage, (&record, &medium), absent).expect(
        "premise: the first tenure's stored record names the key the second tenure's load leaves out",
    );
    assert_eq!(
        absent.units.end - absent.units.start,
        1,
        "premise: the absent entry holds one unit"
    );
    // `stored` held the premise on the layout ahead of this decode of the named checkpoint's rows.
    let rows = super::super::sim_tests::checkpoint_entries(&storage, &medium, (shard(), named));
    let (storage, world) = (capacity_storage(), (&records, &medium));
    let plan = Warm {
        misread,
        alone: Some(WIDE_KEY),
        ..Warm::default()
    };
    let second = warm_tenure_on(&storage, world, (4, covered), &judged, plan);
    assert_eq!(
        (second.outcome, &second.lost, second.report.installed),
        (MetadataOutcome::Open, &Vec::new(), judged.len() as u64),
        "premise: the second tenure's load ends Open without the absent entry, and the tenure serves every other \
         key the first tenure acknowledged"
    );
    let (recorded, placed) = (membership(&storage).2, located(&storage, WIDE_KEY));
    if let Some(plant) = plant {
        plant.write(&storage, &medium, named);
    }
    // One read of the record behind the second tenure serves its landed suffix and the named checkpoint.
    let behind = restart_tests::shard_now(&records);
    let landed = landed_suffix(&storage, (&behind, &medium));
    let written = match landed.as_slice() {
        [Record::Insert(entry)] if entry.key == key(WIDE_KEY) => Ok(place_of(&storage, entry)),
        _ => Err(landed),
    };
    assert_eq!(
        behind.checkpoint,
        Some(named),
        "premise: behind the second tenure the record names the checkpoint it named ahead of that tenure"
    );
    assert_eq!(
        super::super::sim_tests::checkpoint_entries(&storage, &medium, (shard(), named)),
        rows,
        "premise: behind the second tenure the named checkpoint decodes to the rows it held ahead of that tenure"
    );
    assert!(
        rows.iter().all(|row| row.key != key(WIDE_KEY)),
        "premise: no row of the named checkpoint holds the wide fill's key"
    );
    if second.published {
        judged.push(WIDE_KEY);
    }
    let storage = capacity_storage();
    let third = warm_tenure_on(&storage, world, (5, covered), &judged, Warm::default());
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
    Capacity {
        absent,
        second,
        recorded,
        placed,
        written,
        third,
        covered: covered.to_vec(),
        records,
        medium,
    }
}

/// Judges that the second tenure of a history of the unit capacity acknowledged the wide fill: the tenure
/// appended one record to its suffix, and the landed blocks of that suffix, decoded from the media apart from
/// every checkpoint row, hold one record, the insert of the fill's full key, one the first tenure never filled, in
/// the slot and the units the tenure's pool holds it in. That slot and those units are none that the stored
/// record names for the absent entry, so a replay of the record keeps both. Of the records in the range it reads,
/// a replay applies the removal of each that decodes whole, a replacement's removal of its old identity among
/// them, and the insert of each whose entry passes the replay's check ahead of its suffix's first hole (FRONTIER
/// and NO-SKIP of `delta_replay`). So landed blocks that hold no record, another record than that insert or a
/// record beside it fail the judgment: a second record could supply or return the unit the history counts for the
/// absent entry. The history's reading of the landed blocks ([`landed_suffix`]) has held that no block of the
/// suffix stands past them in that range.
fn judge_acknowledged(seen: &Capacity) {
    assert_eq!(
        (seen.second.published, seen.recorded),
        (true, 1),
        "the second tenure acknowledges the wide fill, and appends that one record to its suffix"
    );
    let taken = (seen.written.as_ref()).unwrap_or_else(|landed| {
        panic!(
            "the landed blocks of the second tenure's suffix hold one record, the insert of the wide fill's key: \
             {landed:?}"
        )
    });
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

fn judge_served(seen: &Capacity, (installed, omitted): (u64, u64)) {
    judge_acknowledged(seen);
    let third = &seen.third;
    assert_eq!(
        (
            third.outcome,
            third.report.installed,
            third.report.omitted,
            &third.lost
        ),
        (MetadataOutcome::Open, installed, omitted, &Vec::new()),
        "the third tenure loads warm at the unit capacity and serves every judged key"
    );
}

#[test]
fn a_fill_beside_a_covered_entry_that_brings_the_restored_set_to_the_unit_capacity_is_served() {
    let seen = capacity_history((49, First::default()), (&[1], 0), 1, None);
    assert_eq!(
        seen.second.report.omitted, 1,
        "the second tenure's conversion omits the covered entry"
    );
    judge_served(&seen, (49, 1));
}

#[test]
fn a_fill_beside_an_omitted_entry_that_leaves_the_next_load_one_unit_below_the_capacity_is_served()
{
    let seen = capacity_history((48, First::default()), (&[1], 0), 1, None);
    assert_eq!(
        seen.second.report.omitted, 1,
        "the second tenure's conversion omits the covered entry"
    );
    judge_served(&seen, (48, 1));
}

/// Planted defect: behind the second tenure of the history that ends at the unit capacity, the landed block of
/// its suffix holds a second record behind the insert of the wide fill, the removal of an identity no entry
/// holds. The tenure's count of the records it appended stays one and the third tenure's load ends as in the
/// history without the plant. The landed blocks hold two records, which fails the judgment of the one record.
#[test]
#[should_panic(
    expected = "the landed blocks of the second tenure's suffix hold one record, the insert of the wide fill's key"
)]
fn negative_control_a_second_record_in_the_landed_block_fails_the_judgment_of_the_one_record() {
    let seen = capacity_history((49, First::default()), (&[1], 0), 1, Some(Plant::Beside));
    let third = &seen.third;
    assert_eq!(
        (
            third.outcome,
            third.report.installed,
            third.report.omitted,
            &third.lost
        ),
        (MetadataOutcome::Open, 49, 1, &Vec::new()),
        "premise: the third tenure's load ends as in the history without the plant"
    );
    judge_served(&seen, (49, 1));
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
    let seen = capacity_history((49, First::default()), (&[1], 0), 1, Some(Plant::Past));
    judge_served(&seen, (49, 1));
}

/// Planted defect: behind the second tenure of the history that ends at the unit capacity, the checkpoint the
/// record names holds one row fewer than it held ahead of that tenure. The landed blocks of the tenure's suffix
/// hold the one record, and the premise on the named checkpoint's rows fails ahead of the third tenure's load.
#[test]
#[should_panic(
    expected = "behind the second tenure the named checkpoint decodes to the rows it held ahead of that tenure"
)]
fn negative_control_a_changed_row_of_the_named_checkpoint_fails_its_premise_ahead_of_the_third_load()
 {
    let seen = capacity_history((49, First::default()), (&[1], 0), 1, Some(Plant::Rows));
    judge_served(&seen, (49, 1));
}

fn misread_at_the_unit_capacity() -> Capacity {
    let first = First {
        hole: true,
        after: 1,
        ..First::default()
    };
    capacity_history((48, first), (&[], 1), 49, None)
}

#[test]
fn a_fill_behind_a_misread_suffix_block_whose_unit_would_pass_the_capacity_is_served() {
    let seen = misread_at_the_unit_capacity();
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
    judge_served(&seen, (49, 0));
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

fn unit_of(storage: &Storage<TestPlatform>, n: u8) -> Option<u64> {
    let mut reader = storage.register().expect("premise: a reader registers");
    let lease = lookup(&mut reader, &key(n), 4).ok()?;
    let mut facts = Vec::new();
    storage
        .slot_facts_into(&mut facts)
        .expect("premise: a live pool");
    Some(facts[lease.id().slot_index()].device_unit)
}

const EVICTABLE: [u8; 6] = [1, 2, 3, 4, 5, 6];
const REUSER: u8 = 7;
const LATER: u8 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reuse {
    AnotherKey,
    SameKeyLaterVersion,
}

fn evicted_one<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    resident: &[u8],
) -> (u8, u64) {
    use crate::storage::evict::Commit;
    use crate::storage::evict_tests::generous;
    let before: Vec<(u8, u64)> = (resident.iter())
        .map(|&n| {
            (
                n,
                unit_of(storage, n).expect("premise: the key is resident"),
            )
        })
        .collect();
    let evicted = (0..8).find_map(|_| {
        let report = storage.evict_step(&mut generous(), |_, _| true);
        report.expect("premise: an eviction step").commit
    });
    assert!(
        matches!(evicted, Some(Commit::Evicted { .. })),
        "premise: the owner evicts one object: {evicted:?}"
    );
    landed(storage, dev);
    crate::storage::publication_tests::drain(storage);
    let gone: Vec<(u8, u64)> = (before.iter().copied())
        .filter(|(n, _)| unit_of(storage, *n).is_none())
        .collect();
    let [gone] = gone[..] else {
        panic!("premise: the eviction removed one object: {gone:?}");
    };
    gone
}

fn evicting_first_tenure(reuse: Reuse) -> (Shared, Media, u8) {
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let medium = media(MEDIA);
    let session = session_at(3, 3).get();
    let authority = ServingAuthority::fixture_under(session_over(restart_tests::shard_record(3)))
        .laid_out(layout());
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
    for n in EVICTABLE {
        assert!(
            acknowledged(&storage, &mut dev, n),
            "premise: the fill of key {n} before the checkpoint is acknowledged"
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
    // The history is one that a build which returned a slot at the durable prefix wrote: the volume counts every
    // durable block as certified, so the fill takes the evicted unit above the record's certified end.
    dev.volume.certify_to(u64::MAX);
    let (evicted, unit) = evicted_one(&storage, &mut dev, &EVICTABLE);
    let reuser = match reuse {
        Reuse::AnotherKey => {
            assert!(
                acknowledged(&storage, &mut dev, REUSER),
                "premise: the fill behind the eviction is acknowledged"
            );
            REUSER
        }
        Reuse::SameKeyLaterVersion => {
            use crate::storage::publication_tests::DEADLINE;
            use crate::storage::publish_tests::{TRIES, budget};
            let later = body(REUSER);
            let version = crate::storage::CacheVersion(1);
            let reserved = crate::storage::writable_tests::reserve_at(
                &storage,
                &key(evicted),
                version,
                4,
                later.len(),
            );
            let mut fill = reserved.expect("premise: the later version reserves");
            let payload: Vec<u8> = key(evicted)[..4].iter().chain(&later).copied().collect();
            dev.fill(&mut fill, &payload);
            let published = fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget());
            drop(published.expect("premise: the later version of the evicted key is acknowledged"));
            crate::storage::publication_tests::drain(&storage);
            evicted
        }
    };
    assert_eq!(
        unit_of(&storage, reuser),
        Some(unit),
        "premise: the fill takes the payload unit the eviction freed"
    );
    landed(&storage, &mut dev);
    drop(dev);
    (records, medium, evicted)
}

fn behind_an_eviction(reuse: Reuse) -> (u8, Tenure, Tenure) {
    let (records, medium, evicted) = evicting_first_tenure(reuse);
    let asked: Vec<u8> = EVICTABLE.into_iter().chain([REUSER]).collect();
    let plan = Warm {
        misread: 2,
        alone: Some(LATER),
        ..Warm::default()
    };
    let second = warm_tenure(&records, &medium, (4, &[]), &asked, plan);
    let asked: Vec<u8> = asked.into_iter().chain([LATER]).collect();
    let third = warm_tenure(&records, &medium, (5, &[]), &asked, Warm::default());
    (evicted, second, third)
}

#[test]
fn an_evicted_key_whose_unit_the_owners_next_fill_took_reads_as_a_key_mismatch_behind_the_closed_end()
 {
    use crate::storage::HeaderMismatch;
    let tenures = ["the second tenure", "the third tenure"];
    let (evicted, second, third) = behind_an_eviction(Reuse::AnotherKey);
    assert!(
        second.published,
        "premise: the second tenure recorded its suffix and acknowledged its fill"
    );
    let mismatch = vec![(evicted, ReadStatus::HeaderMismatch(HeaderMismatch::Key), 0)];
    for (what, tenure) in tenures.into_iter().zip([&second, &third]) {
        assert_eq!(tenure.outcome, MetadataOutcome::Open, "{what}");
        assert_eq!(
            (&tenure.lost, &tenure.missing, &tenure.refused),
            (&vec![evicted, REUSER], &vec![REUSER], &mismatch),
            "{what}: the read of the evicted object ends as a key mismatch at its first extent with no byte delivered, \
             which a GET answers `Missing`; the fill that took its unit answers missing; and every other object \
             serves its bytes, at the third tenure the fill that the second tenure acknowledged among them \
             (Plant::OpenTail fails here)"
        );
    }
    assert_eq!(
        (second.report.suffix_tails, third.report.suffix_closed),
        (1, 1),
        "the second load takes the two blocks for the tail, and the third counts the closed suffix"
    );
    let (evicted, second, third) = behind_an_eviction(Reuse::SameKeyLaterVersion);
    assert!(
        second.published,
        "premise: the second tenure recorded its suffix and acknowledged its fill"
    );
    for (what, tenure) in tenures.into_iter().zip([&second, &third]) {
        let allocation = match tenure.refused.as_slice() {
            [
                (n, ReadStatus::HeaderMismatch(HeaderMismatch::Allocation { expected, found }), 0),
            ] => *n == evicted && expected != found,
            _ => false,
        };
        assert!(
            allocation && !tenure.missing.contains(&evicted),
            "{what}: the lookup finds the evicted key's entry, and its read ends as an allocation mismatch with \
             no byte delivered, which a GET answers `IntegrityError` and not `Missing`: missing {:?}, short of \
             complete {:?}",
            tenure.missing,
            tenure.refused
        );
    }
}

fn behind_an_open_tail<R>(history: impl FnOnce() -> R) -> R {
    with_open_tail(|| super::super::sim_tests::inline(history))
}

#[test]
fn control_with_the_closed_suffix_read_the_eviction_and_the_fill_behind_it_apply() {
    let (evicted, _, third) = behind_an_open_tail(|| behind_an_eviction(Reuse::AnotherKey));
    assert_eq!(
        (third.outcome, third.report.suffix_closed),
        (MetadataOutcome::Open, 0)
    );
    let gone = vec![evicted];
    assert_eq!(
        (&third.lost, &third.missing, &third.refused),
        (&gone, &gone, &vec![]),
        "under the replay's plant OpenTail the third tenure's load applies the eviction's REMOVE and the \
         INSERT of the fill behind it: the evicted key alone answers missing, and no read ends short of \
         complete"
    );
}

fn removal_in_the_misread_block() -> Capacity {
    let first = First {
        removed: Some(1),
        ..First::default()
    };
    capacity_history((49, first), (&[1], 1), 1, None)
}

#[test]
fn a_fill_beside_a_covered_entry_whose_removal_stands_in_a_closed_block_is_served_at_the_unit_capacity()
 {
    let seen = removal_in_the_misread_block();
    let second = seen.second.report;
    assert_eq!(
        (second.suffix_tails, second.suffix_damage, second.omitted),
        (1, 0, 1),
        "the second tenure's load takes the block of the INVALIDATE's REMOVE for the tail, and its conversion \
         omits the covered entry"
    );
    let third = &seen.third;
    assert_eq!(
        (
            third.outcome,
            third.report.suffix_closed,
            third.report.installed,
            third.report.omitted
        ),
        (MetadataOutcome::Open, 1, 49, 1),
        "the third tenure's load stops the first tenure's suffix at its certified end, below the REMOVE, and its \
         conversion omits the covered entry again (Plant::OpenTail fails here)"
    );
    judge_served(&seen, (49, 1));
}

#[test]
fn control_with_the_closed_suffix_read_the_removal_applies_and_the_next_load_opens_at_the_unit_capacity()
 {
    let third = behind_an_open_tail(removal_in_the_misread_block).third;
    let load = third.report;
    assert_eq!(
        (
            third.outcome,
            load.suffix_closed,
            load.installed,
            load.omitted
        ),
        (MetadataOutcome::Open, 0, 49, 0),
        "under the replay's plant OpenTail the third tenure's load reads the first tenure's suffix to its end, applies \
         the REMOVE, opens with 49 entries at the unit capacity and omits none"
    );
}

/// Tenures of 64, 41 and 64 slots under the replay's planted `OpenTail`, with each load's recovery jobs on the
/// calling thread, where the plant is armed: the third tenure's load reads the first
/// tenure's suffix over its recorded range, applies the insert of the misread block beside the second tenure's
/// fill and refuses `Entries`, and the history fails its retention assertion.
#[test]
fn control_with_the_closed_suffix_read_the_third_load_refuses_the_entries_the_misread_block_adds() {
    let cap = layout().entries as usize;
    let Narrowed {
        published,
        judged,
        third,
        ..
    } = behind_an_open_tail(|| narrowed_successor(cap, true));
    assert!(
        published,
        "premise: the second tenure acknowledges its fill"
    );
    assert_eq!(
        (third.outcome, &third.lost),
        (
            MetadataOutcome::Unloadable(crate::storage::recovery::LoadRefusal::Entries),
            &judged
        ),
        "under the replay's plant OpenTail the third tenure's load refuses `Entries`"
    );
}

/// The history at the unit capacity behind a misread block, under the replay's planted `OpenTail`: the third
/// tenure's load reads the first tenure's suffix over its recorded range, counts the unit of the misread block's
/// entry beside the wide fill's and refuses `Units`, and the history fails its judgment of the third load.
#[test]
fn control_with_the_closed_suffix_read_the_third_load_refuses_the_units_the_misread_block_adds() {
    let seen = behind_an_open_tail(misread_at_the_unit_capacity);
    judge_acknowledged(&seen);
    let third = &seen.third;
    assert_eq!(
        (third.outcome, third.report.installed, third.report.omitted),
        (
            MetadataOutcome::Unloadable(crate::storage::recovery::LoadRefusal::Units),
            0,
            0
        ),
        "under the replay's plant OpenTail the third tenure's load refuses `Units`"
    );
}

#[derive(Clone, Copy, Debug)]
enum Omitted {
    AbsentRow,
    AbsentInsert,
    Expired,
    Widened { over: bool, evicted: bool },
}

const FIXTURE_READING: (u64, u64) = (TEST_EARLIEST, TEST_EARLIEST + 2_000_000);

const USABLE: u64 = 17;

const PAST_EVERY_DEADLINE: u64 = 5_000_000_000_000_000;

fn reserved_storage() -> Storage<TestPlatform> {
    storage_changed(|config| {
        config.body_cap = WIDE as usize * crate::storage::IO_UNIT;
        config.volume.reserve_units = 48;
    })
}

struct OmittedEntry {
    kind: Omitted,
    kept: (u8, Located),
    pairs: Vec<(u64, u32)>,
    places: Vec<Located>,
    readings: [(u64, u64); 2],
    second: Tenure,
    fills: Result<Vec<(u8, Located)>, Vec<Record>>,
    third: Tenure,
    fourth: Option<Tenure>,
    kept_by_third: [bool; 2],
    pools: [((u64, u64), usize); 2],
    covered: Vec<u8>,
    records: Shared,
    medium: Media,
}

fn omitted_entry(kind: Omitted) -> OmittedEntry {
    use super::super::sim_tests::checkpoint_entries;
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let storage = reserved_storage();
    let payload = storage.pool().descriptor().geometry.payload_units();
    assert_eq!(payload - 48, USABLE, "premise: the pool's usable units");
    let over = matches!(kind, Omitted::Widened { over: true, .. });
    let evicts = matches!(kind, Omitted::Widened { evicted: true, .. });
    let (before, plan, kept) = match kind {
        Omitted::AbsentRow | Omitted::Expired | Omitted::Widened { .. } => {
            let plan = First {
                evicts,
                ..First::default()
            };
            (3, plan, 1)
        }
        Omitted::AbsentInsert => {
            let plan = First {
                hole: true,
                after: 1,
                ..First::default()
            };
            (2, plan, 3)
        }
    };
    let absent = matches!(kind, Omitted::AbsentRow | Omitted::AbsentInsert);
    UNTRUSTED.with(|untrusted| untrusted.set(absent));
    let (records, medium, filled) = first_tenure_on(&storage, before, plan);
    UNTRUSTED.with(|untrusted| untrusted.set(false));
    let left: &[u8] = if evicts { &[2, 3] } else { &[1, 2, 3] };
    assert_eq!(
        filled, left,
        "premise: the first tenure's three fills, without the kept key where the tenure evicts it"
    );
    let covered = match kind {
        Omitted::Widened { over: false, .. } => vec![2],
        _ => Vec::new(),
    };
    for &n in &covered {
        super::super::sim_tests::acknowledged_invalidation(&records, key(n));
    }
    let record = restart_tests::shard_now(&records);
    let named =
        (record.checkpoint).expect("premise: the first tenure's record names its checkpoint");
    let rows = checkpoint_entries(&storage, &medium, (shard(), named));
    let mut inserts = landed_suffix(&storage, (&record, &medium));
    if evicts {
        assert!(
            matches!(
                inserts.as_slice(),
                [Record::Remove { identity, cause: crate::storage::recovery::delta::Cause::Evict }]
                    if identity.key == key(kept)
            ),
            "premise: the first tenure's suffix holds one record, the removal of the evicted key {kept}: {inserts:?}"
        );
        inserts.clear();
    }
    let inserts = inserts.into_iter().map(|record| match record {
        Record::Insert(entry) => entry,
        other => panic!("premise: the first tenure's suffix holds inserts alone: {other:?}"),
    });
    let entries: Vec<_> = rows.iter().cloned().chain(inserts).collect();
    let pairs: Vec<_> = (entries.iter())
        .map(|entry| (entry.deadline_ns, entry.lifetime_ms))
        .collect();
    let places = (entries.iter())
        .map(|entry| place_of(&storage, entry))
        .collect();
    let last = pairs.iter().map(|pair| pair.0).max().unwrap_or_default();
    let past = TEST_EARLIEST + PAST_EVERY_DEADLINE;
    let readings = match kind {
        Omitted::AbsentRow | Omitted::AbsentInsert => [FIXTURE_READING; 2],
        Omitted::Expired => [(past, past + 2_000_000); 2],
        Omitted::Widened { .. } => [
            (last, last + 2_000_000),
            (last.saturating_sub(1), last + 3_000_000),
        ],
    };
    let place = stored(&storage, (&record, &medium), kept)
        .expect("premise: the first tenure's stored record names the kept key");
    READING.with(|reading| reading.set(readings[0]));
    let (storage, world) = (reserved_storage(), (&records, &medium));
    let plan = Warm {
        misread: u32::from(evicts),
        fill: NEW.filter(|_| !over),
        alone: Some(WIDE_KEY),
        ..Warm::default()
    };
    let second = warm_tenure_on(&storage, world, (4, &covered), &[], plan);
    let behind = restart_tests::shard_now(&records);
    assert_eq!(
        (
            behind.checkpoint,
            checkpoint_entries(&storage, &medium, (shard(), named))
        ),
        (Some(named), rows),
        "premise: behind the second tenure the record names the first tenure's checkpoint, whose rows stand"
    );
    let landed = landed_suffix(&storage, (&behind, &medium));
    let filled = |record: &Record| match record {
        Record::Insert(entry) => {
            let n = (1..=u8::MAX).find(|&n| key(n) == entry.key)?;
            Some((n, place_of(&storage, entry)))
        }
        _ => None,
    };
    let fills = (landed.iter().map(filled).collect::<Option<Vec<_>>>()).ok_or(landed);
    let storage = reserved_storage();
    let served: Vec<u8> = (plan.fill.map(|(new, _)| new).into_iter())
        .chain([WIDE_KEY])
        .collect();
    READING.with(|reading| reading.set(readings[1]));
    let named_by = |record: &ShardRecord| (record.checkpoint, record.cut, record.ancestry);
    let before = (named_by(&behind), medium.borrow().clone());
    let third = warm_tenure_on(&storage, world, (5, &covered), &served, Warm::default());
    let kept_by_third = [
        named_by(&restart_tests::shard_now(&records)) == before.0,
        *medium.borrow() == before.1,
    ];
    let fresh = reserved_storage();
    let pools = [
        (units(&fresh), resident(&fresh)),
        (units(&storage), resident(&storage)),
    ];
    let fourth = matches!(kind, Omitted::Widened { over: false, .. }).then(|| {
        READING.with(|reading| reading.set(readings[0]));
        let storage = reserved_storage();
        warm_tenure_on(&storage, world, (6, &covered), &served, Warm::default())
    });
    READING.with(|reading| reading.set(FIXTURE_READING));
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
    OmittedEntry {
        kind,
        kept: (kept, place),
        pairs,
        places,
        readings,
        second,
        fills,
        third,
        fourth,
        kept_by_third,
        pools,
        covered,
        records,
        medium,
    }
}

fn judge_omitted_entry(seen: &OmittedEntry) {
    let skipped = |entries: u64| match seen.kind {
        Omitted::Expired | Omitted::Widened { .. } => (0, entries),
        Omitted::AbsentRow | Omitted::AbsentInsert => (entries, 0),
    };
    let covered = seen.covered.len() as u64;
    let (absent, expired) = skipped(3 - covered);
    let (kept, place) = &seen.kept;
    let [second, third] = seen.readings;
    let omitted = |&(deadline_ns, lifetime_ms): &(u64, u32)| match seen.kind {
        Omitted::Expired | Omitted::Widened { .. } => lifetime_ms > 0 && deadline_ns <= second.0,
        Omitted::AbsentRow | Omitted::AbsentInsert => (deadline_ns, lifetime_ms) == (0, 0),
    };
    assert!(
        seen.pairs.len() == 3 && seen.pairs.iter().all(omitted),
        "premise: the first tenure's stored record holds three entries, each with the absent pair, or with a \
         present pair whose deadline lies at or below the earliest bound of the second load's reading: {:?}",
        seen.pairs
    );
    assert_eq!(
        (
            seen.second.outcome,
            seen.second.report.installed,
            (seen.second.report.omitted, seen.second.report.expired)
        ),
        (MetadataOutcome::Open, 0, (covered + absent, expired)),
        "the second tenure's load opens and leaves out the three entries: it counts each covered one as omitted, \
         though its pair reads finally expired, and each other one by its pair"
    );
    let fills = seen.fills.as_ref().unwrap_or_else(|landed| {
        panic!("the landed blocks of the second tenure's suffix hold inserts alone: {landed:?}")
    });
    let new = NEW.map_or(0, |(new, _)| new);
    let over = matches!(seen.kind, Omitted::Widened { over: true, .. });
    let acknowledged = if over {
        vec![WIDE_KEY]
    } else {
        vec![new, WIDE_KEY]
    };
    assert_eq!(
        fills.iter().map(|fill| fill.0).collect::<Vec<_>>(),
        acknowledged,
        "the second tenure's suffix holds its fills, each durable"
    );
    assert_eq!(
        seen.second.acknowledged, acknowledged,
        "the second tenure acknowledged each of its fills to its caller, in their order"
    );
    if over {
        let fill = &fills[0].1;
        for place in &seen.places {
            let inside = fill.units.start <= place.units.start && place.units.end <= fill.units.end;
            assert!(
                inside && fill.slot != place.slot,
                "the one fill holds the units of each of the three entries and the slot of none: {fill:?} \
                 beside {place:?}"
            );
        }
    } else {
        assert_eq!(
            (fills.iter())
                .map(|fill| fill.1.units.end - fill.1.units.start)
                .sum::<u64>(),
            USABLE,
            "the two fills take the pool's usable units"
        );
        for (n, fill) in fills {
            assert!(
                n != kept && !fill.shares(place),
                "the fill of key {n} shares its key, its slot or a unit with the kept entry of key {kept}: \
                 {fill:?} beside {place:?}"
            );
        }
    }
    let ended = |tenure: &Tenure| {
        let report = &tenure.report;
        let left_out = (report.omitted, report.expired);
        let counts = (report.installed, left_out, report.slot_superseded);
        (tenure.outcome, report.cause, counts, tenure.lost.clone())
    };
    let Omitted::Widened { .. } = seen.kind else {
        assert_eq!(
            ended(&seen.third),
            (MetadataOutcome::Open, None, (2, skipped(1), 2), Vec::new()),
            "the third tenure's load opens at the unit capacity beside the entry it omits, and serves both fills"
        );
        return;
    };
    let straddled =
        |&(deadline_ns, _): &(u64, u32)| third.0 < deadline_ns && deadline_ns <= third.1;
    let width = crate::storage::volume::config::TEST_CLOCK.max_uncertainty_ns;
    assert!(
        seen.pairs.iter().all(straddled) && third.1 - third.0 <= width && second.0 <= third.1,
        "premise: the third load's reading is one the contract admits, its earliest bound lies below each \
         entry's deadline and its latest bound at or past it and at or past the second reading's earliest \
         bound: {third:?} behind {second:?} over {:?}",
        seen.pairs
    );
    if over {
        assert_eq!(
            ended(&seen.third),
            (MetadataOutcome::Open, None, (1, skipped(0), 3), Vec::new()),
            "the fill's insert supersedes the three entries whose units it holds ahead of any clock verdict, \
             so the third load opens under the wider reading and serves the fill"
        );
        return;
    }
    assert_eq!(
        ended(&seen.third),
        (
            MetadataOutcome::Unloadable(crate::storage::recovery::LoadRefusal::Units),
            None,
            (0, skipped(0), 2),
            acknowledged
        ),
        "under a reading whose earliest bound lies below the kept entry's deadline the third load restores \
         that entry as an expired member beside the two fills and refuses the units past the capacity; the \
         units of the two fills fit the capacity, so the refusal names no cause"
    );
    let account = |cause: Option<LoadCause>| crate::host::fallback::Account {
        outcome: seen.third.outcome,
        cause,
        unread_units: seen.third.report.unread_units,
        failed_read: seen.third.report.failed_reads.any,
        unread_blocks: seen.third.report.suffix_missed,
        authority: crate::failover::serving::State::Recovering,
        identity: true,
        covered: true,
        cold_root: true,
        spent: false,
    };
    let verdict = |cause| crate::host::fallback::decide(&account(cause));
    assert_eq!(
        (
            verdict(seen.third.report.cause),
            verdict(Some(LoadCause::Limit))
        ),
        (
            crate::host::fallback::Verdict::Hold(crate::host::fallback::Held::Cause),
            crate::host::fallback::Verdict::Drop
        ),
        "the fallback's verdict over the third load's account, with each other gate met, holds on the load's \
         cause; control: the same account under the cause `Limit` drops, so no other gate held it"
    );
    assert_eq!(
        seen.kept_by_third, [true; 2],
        "the refused third load left the checkpoint, the cut and the suffixes that the shard record names, \
         and every byte of the media, as the second tenure left them"
    );
    assert_eq!(
        seen.pools[1], seen.pools[0],
        "the refused third load left its pool as a fresh storage holds it: the same free and placeable \
         units and no resident slot"
    );
    let fourth = (seen.fourth.as_ref()).expect("the history runs a fourth tenure");
    assert_eq!(
        ended(fourth),
        (MetadataOutcome::Open, None, (2, skipped(1), 2), Vec::new()),
        "control: a load under the second load's reading omits the entry again and serves both fills, so the \
         wider reading alone refused the third load"
    );
}

#[test]
fn a_load_at_the_unit_capacity_beside_an_omitted_row_of_an_absent_pair_opens_and_serves_the_fills()
{
    judge_omitted_entry(&omitted_entry(Omitted::AbsentRow));
}

#[test]
fn a_load_at_the_unit_capacity_beside_an_omitted_insert_of_an_absent_pair_opens_and_serves_the_fills()
 {
    judge_omitted_entry(&omitted_entry(Omitted::AbsentInsert));
}

#[test]
fn a_load_at_the_unit_capacity_beside_an_omitted_row_of_an_expired_pair_opens_and_serves_the_fills()
{
    judge_omitted_entry(&omitted_entry(Omitted::Expired));
}

#[test]
fn a_load_under_a_wider_reading_restores_an_entry_omitted_as_expired_and_refuses_units_beside_the_fills()
 {
    let seen = omitted_entry(Omitted::Widened {
        over: false,
        evicted: false,
    });
    judge_omitted_entry(&seen);
    judge_held(&seen);
}

fn judge_held(seen: &OmittedEntry) {
    use crate::failover::records::CoveragePage;
    use crate::host::fallback::{Fallback, Held, reach_tests::Host};
    use crate::storage::page_coverage::{Interval, encode_entries, page_of};
    let world = (&seen.records, &seen.medium);
    let read = |reading: (u64, u64)| {
        let (clock, readings) = ScriptedClock::with_script();
        readings.trusted(reading.0, reading.1);
        clock
    };
    let before = restart_tests::shard_now(&seen.records);
    assert!(
        before.checkpoint.is_some() && !before.ancestry.as_slice().is_empty() && before.cut == 0,
        "premise: ahead of the restart the record names a checkpoint and a suffix, at cut 0: {before:?}"
    );
    let stored = seen.medium.borrow().clone();
    let (fence, ended, cause, fallen) =
        Host::fallen(world, &reserved_storage(), read(seen.readings[1]));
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
                ..CoveragePage::default()
            }
        })
        .collect();
    assert_eq!(
        stand, fenced,
        "behind the restart every coverage page stands under the restarted host's fence, and the pages hold \
         version 0 of keys {:?}, which the coverage of the loads held, and no other entry",
        seen.covered
    );
    assert_eq!(
        (ended, cause),
        (
            MetadataOutcome::Unloadable(crate::storage::recovery::LoadRefusal::Units),
            None
        ),
        "a host that restarts over the record under the wider reading refuses its load as the third tenure did"
    );
    assert!(
        matches!(fallen, Fallback::Held(Held::Cause)),
        "the host's fallback holds on the load's cause and issues no drop: {fallen:?}"
    );
    let held = ShardRecord {
        attempts: before.attempts + 1,
        ..before
    };
    assert_eq!(
        (
            restart_tests::shard_now(&seen.records),
            *seen.medium.borrow() == stored
        ),
        (held, true),
        "behind the hold the record names the checkpoint, the cut and the suffixes it named ahead of the restart \
         and differs by the restart's one attempt alone, and every byte of the media stands"
    );
    let storage = reserved_storage();
    let covered: Vec<[u8; 32]> = seen.covered.iter().map(|&n| key(n)).collect();
    let fills: Vec<u8> = NEW
        .map(|(new, _)| new)
        .into_iter()
        .chain([WIDE_KEY])
        .collect();
    let asked: Vec<u8> = (1..=3).chain(fills.iter().copied()).collect();
    let found = || {
        let mut reader = storage.register().expect("premise: a reader registers");
        let answer = |n: &u8| match lookup(&mut reader, &key(*n), 4) {
            Ok(_) => (*n, Some(true)),
            Err(LookupError::Missing) => (*n, Some(false)),
            Err(_) => (*n, None),
        };
        asked.iter().map(answer).collect::<Vec<_>>()
    };
    let (warm, readiness, installed, admits, found) =
        Host::cold(world, &storage, read(seen.readings[0]), &covered, found);
    let leased: Vec<(u8, Option<bool>)> = (asked.iter())
        .map(|n| (*n, Some(fills.contains(n))))
        .collect();
    assert_eq!(
        (warm, readiness, installed, found),
        (true, crate::storage::Readiness::Live, 2, leased),
        "the next start of the host, under the second load's reading, takes the warm source the record still \
         names, omits the entry again and reaches Live with the two fills installed; a lookup of each of those \
         two keys returns a lease, a lookup of each key of the first tenure answers missing, and none ends in \
         another error"
    );
    assert_eq!(
        admits,
        [false],
        "the warm start's fencing refuses version 0 of the covered key"
    );
}

#[test]
fn an_evicted_entry_whose_removal_stands_in_a_closed_block_is_restored_under_a_wider_reading_and_refuses_units()
 {
    let seen = omitted_entry(Omitted::Widened {
        over: false,
        evicted: true,
    });
    judge_omitted_entry(&seen);
    let (second, third) = (seen.second.report, seen.third.report);
    assert_eq!(
        (
            second.suffix_tails,
            second.suffix_damage,
            third.suffix_closed
        ),
        (1, 0, 1),
        "the second load takes the block of the eviction's REMOVE for the tail, and the third stops the first \
         tenure's suffix at its certified end, below the REMOVE"
    );
}

#[test]
fn control_with_the_closed_suffix_read_the_eviction_applies_and_the_load_under_the_wider_reading_opens()
 {
    let kind = Omitted::Widened {
        over: false,
        evicted: true,
    };
    let third = behind_an_open_tail(|| omitted_entry(kind)).third;
    let load = third.report;
    assert_eq!(
        (third.outcome, load.cause, &third.lost),
        (MetadataOutcome::Open, None, &vec![])
    );
    let counts = (
        load.installed,
        load.omitted,
        load.expired,
        load.slot_superseded,
    );
    assert_eq!(
        counts,
        (2, 0, 0, 2),
        "under the replay's plant OpenTail the third load applies the eviction's REMOVE, so it opens under the wider \
         reading with both fills and omits no entry"
    );
}

#[test]
fn a_fill_over_the_units_of_entries_omitted_as_expired_supersedes_them_at_a_load_under_a_wider_reading()
 {
    judge_omitted_entry(&omitted_entry(Omitted::Widened {
        over: true,
        evicted: false,
    }));
}

#[test]
fn a_suffix_insert_of_the_incarnation_0_in_a_sound_entry_s_slot_refuses_the_load_as_a_stale_write()
{
    use super::super::sim_tests::{block_records_at, block_unit, checkpoint_entries};
    use crate::storage::IO_UNIT;
    use crate::storage::recovery::delta::Block;
    use crate::storage::recovery::delta_tests::packed_at;
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let storage = storage(1);
    let plan = First {
        after: 1,
        ..First::default()
    };
    let (records, medium, kept) = first_tenure_on(&storage, 3, plan);
    assert_eq!(kept, [1, 2, 3, 4], "premise: the first tenure's four fills");
    let record = restart_tests::shard_now(&records);
    let named =
        (record.checkpoint).expect("premise: the first tenure's record names its checkpoint");
    let rows = checkpoint_entries(&storage, &medium, (shard(), named));
    let sound = (rows.iter().find(|row| row.key == key(1)))
        .expect("premise: the checkpoint holds the row of key 1");
    let (log, durable, next) = storage
        .with_suffix(|log| (log.recorded(), log.durable(), log.next_seq()))
        .expect("premise: the capture mutex");
    assert_eq!(
        (durable, next),
        (log.start + 1, 1),
        "premise: the tenure appended one record to its suffix, in the one block that landed"
    );
    let unit = block_unit(log.start) as usize;
    let held = block_records_at(&medium.borrow(), unit, log.session, log.start);
    assert_eq!(
        held.len(),
        1,
        "premise: the landed block holds the tenure's one record"
    );
    // The planted insert takes the slot of key 1's row under another key, at the incarnation 0 and with the absent
    // pair, on a unit that no entry of the record holds.
    let stray = crate::storage::CaptureEntry {
        key: key(STRAY),
        allocation: (sound.slot() as u64) << 32,
        session: log.session,
        deadline_ns: 0,
        lifetime_ms: 0,
        extents: vec![
            crate::storage::ExtentLocator::new(40, 1)
                .expect("premise: a locator of one unit")
                .bits(),
        ],
        ..sound.clone()
    };
    let planted = Record::Insert(stray);
    let first = Block {
        shard: shard(),
        session: log.session,
        lsn: log.start,
    };
    let packed = packed_at(first, (0..).zip(&held).chain([(1, &planted)]));
    let [block] = packed.as_slice() else {
        panic!("premise: the plant fits one block");
    };
    medium.borrow_mut()[unit * IO_UNIT..][..IO_UNIT].copy_from_slice(&block[..]);
    assert_eq!(
        block_records_at(&medium.borrow(), unit, log.session, log.start),
        [held[0].clone(), planted],
        "premise: the planted block passes its checks and decodes to the tenure's record and the insert"
    );
    let plan = Warm {
        damaged: 1,
        ..Warm::default()
    };
    let second = warm_tenure(&records, &medium, (4, &[]), &kept, plan);
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
    let report = &second.report;
    assert_eq!(
        (
            second.outcome,
            report.cause,
            (report.installed, report.slot_superseded)
        ),
        (
            MetadataOutcome::Unloadable(crate::storage::recovery::LoadRefusal::StaleWrite),
            Some(LoadCause::Saved),
            (0, 0)
        ),
        "the load refuses the record for the insert that no writer makes, which supersedes no checkpoint row"
    );
}

/// How the second tenure of a history of a hidden entry fills over the entry that its own load left out.
#[derive(Clone, Copy, Debug)]
enum Over {
    /// A fill of another key, alone, which takes the lowest free unit: the unit of the entry the load left out.
    Another(u8),
    /// A fill of the left-out entry's own key at version 1, above the version 0 that the load's coverage holds.
    Later,
}

/// What a history of a hidden entry showed. An entry is hidden where a load left it out, a fill of that tenure
/// took its key or its unit, so that the next load reads it as superseded, and that next tenure removed the fill.
struct Hidden {
    /// The key of the entry that the second tenure's load leaves out, and where the first tenure's stored record
    /// places it.
    absent: (u8, Located),
    second: Tenure,
    /// The key of the fill that the second tenure offers over that entry, and where its pool holds the fill.
    over: (u8, Option<Located>),
    third: Tenure,
    /// Where the third tenure's pool holds the wide fill.
    wide: Option<Located>,
    /// The records of the third tenure's landed suffix.
    third_suffix: Vec<Record>,
    fourth: Tenure,
    /// The keys judged at the last load: each key whose fill a tenure acknowledged, but for the key of the hidden
    /// entry and the key of the removed fill.
    judged: Vec<u8>,
    records: Shared,
    medium: Media,
}

/// A history of a hidden entry under one coverage, four tenures over [`capacity_storage`] under an entry cap of 82.
/// The first tenure publishes a checkpoint of `before` one-unit fills and runs `first`. The second loads under a
/// coverage that holds version 0 of `absent`, so its conversion leaves that entry out, and offers the fill of
/// `over`; it publishes no checkpoint. The third loads the same record under the same coverage, removes the second
/// tenure's fill by a recorded removal, services its pool and attempts the wide fill. The fourth loads under the
/// same coverage with no fault. The store's page holds version 0 of `absent` under the first tenure's fence, for
/// a host that starts over the store behind the last tenure.
fn hidden_entry(before: u8, first: First, absent: u8, over: Over) -> Hidden {
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let storage = capacity_storage();
    let (records, medium, kept) = first_tenure_on(&storage, before, first);
    assert!(
        kept.contains(&absent),
        "premise: the first tenure acknowledged the fill of key {absent}"
    );
    super::super::sim_tests::acknowledged_invalidation(&records, key(absent));
    let record = restart_tests::shard_now(&records);
    let place = stored(&storage, (&record, &medium), absent)
        .expect("premise: the first tenure's stored record names the absent key");
    let mut judged: Vec<u8> = kept.into_iter().filter(|&n| n != absent).collect();
    let world = (&records, &medium);
    let covered = [absent];
    let (plan, filled) = match over {
        Over::Another(n) => (
            Warm {
                alone: Some(n),
                ..Warm::default()
            },
            n,
        ),
        Over::Later => (
            Warm {
                later: Some(absent),
                ..Warm::default()
            },
            absent,
        ),
    };
    let storage = capacity_storage();
    let second = warm_tenure_on(&storage, world, (4, &covered), &judged, plan);
    let held = located(&storage, filled);
    if second.acknowledged.contains(&filled) {
        judged.push(filled);
    }
    let plan = Warm {
        removes: Some(filled),
        alone: Some(WIDE_KEY),
        ..Warm::default()
    };
    let storage = capacity_storage();
    let third = warm_tenure_on(&storage, world, (5, &covered), &judged, plan);
    let wide = located(&storage, WIDE_KEY);
    let behind = restart_tests::shard_now(&records);
    let third_suffix = match third.outcome {
        MetadataOutcome::Open => landed_suffix(&storage, (&behind, &medium)),
        _ => Vec::new(),
    };
    judged.retain(|&n| n != filled);
    if third.acknowledged.contains(&WIDE_KEY) {
        judged.push(WIDE_KEY);
    }
    let storage = capacity_storage();
    let fourth = warm_tenure_on(&storage, world, (6, &covered), &judged, Warm::default());
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
    Hidden {
        absent: (absent, place),
        second,
        over: (filled, held),
        third,
        wide,
        third_suffix,
        fourth,
        judged,
        records,
        medium,
    }
}

/// For each key of `asked`, whether a lookup on `storage` returned a lease: `Some(false)` where the lookup ended
/// `Missing`, and `None` where it ended in another error.
fn answers(storage: &Storage<TestPlatform>, asked: &[u8]) -> Vec<(u8, Option<bool>)> {
    let mut reader = storage.register().expect("premise: a reader registers");
    let answer = |n: &u8| match lookup(&mut reader, &key(*n), 4) {
        Ok(_) => (*n, Some(true)),
        Err(LookupError::Missing) => (*n, Some(false)),
        Err(_) => (*n, None),
    };
    asked.iter().map(answer).collect()
}

/// Holds the steps of a history of a hidden entry from the second tenure's fill to the third tenure's end. The
/// second tenure acknowledges one fill: of the entry's own key where `same_key`, and otherwise in the entry's unit
/// and in another slot. The third load opens and omits nothing, since that fill's insert supersedes the entry. The
/// third tenure records the removal of that fill and acknowledges the wide fill, and its landed suffix holds those
/// two records and no other. The wide fill holds [`WIDE`] units, in a slot and in units that the entry never held,
/// so the insert of the wide fill supersedes the entry at no load.
fn judge_hidden(seen: &Hidden, same_key: bool) {
    let (absent, place) = &seen.absent;
    let (filled, over) = &seen.over;
    let over = over
        .as_ref()
        .expect("premise: the second tenure's pool holds its fill");
    assert_eq!(
        (&seen.second.acknowledged, filled == absent),
        (&vec![*filled], same_key),
        "premise: the second tenure acknowledges one fill, of the key of the entry its load left out or of \
         another key"
    );
    assert!(
        same_key || (over.units == place.units && over.slot != place.slot),
        "premise: the fill of another key holds the unit of the entry the load left out, in another slot: \
         {over:?} beside {place:?}"
    );
    assert_eq!(
        (
            seen.third.outcome,
            seen.third.report.omitted,
            seen.third.removed,
            &seen.third.acknowledged
        ),
        (MetadataOutcome::Open, 0, true, &vec![WIDE_KEY]),
        "premise: the third tenure's load opens and omits nothing, since the second tenure's insert supersedes the \
         entry; its removal of that insert's member is recorded and it acknowledges the wide fill"
    );
    assert!(
        matches!(
            seen.third_suffix.as_slice(),
            [Record::Remove { identity, .. }, Record::Insert(entry)]
                if identity.key == key(*filled) && entry.key == key(WIDE_KEY)
        ),
        "premise: the third tenure's landed suffix holds the removal of the second tenure's fill and the insert \
         of the wide fill, and no other record: {:?}",
        seen.third_suffix
    );
    let wide = (seen.wide.as_ref()).expect("premise: the third tenure's pool holds the wide fill");
    assert!(
        wide.units.end - wide.units.start == u64::from(WIDE) && !wide.shares(place),
        "premise: the wide fill holds {WIDE} units, and its slot and its units are none the entry held: {wide:?} \
         beside {place:?}"
    );
}

/// Judges a history of a hidden entry under one coverage ([`hidden_entry`]). The second load leaves the covered
/// entry out, and the steps of [`judge_hidden`] follow. The end: the last load, with no fault and under the same
/// coverage, opens with no cause, installs the 48 other entries of the first tenure and the wide fill, leaves the
/// covered entry out again and serves every judged key. A host that starts over the same record takes the warm
/// source the record names, reaches `Live` with those 49 entries, finds every judged key, and refuses version 0
/// of the covered key, which no lookup finds.
fn judge_served_behind_the_removal(seen: &Hidden, same_key: bool) {
    use crate::host::fallback::reach_tests::Host;
    assert_eq!(
        (seen.second.outcome, seen.second.report.omitted),
        (MetadataOutcome::Open, 1),
        "premise: the second tenure's load opens and its conversion leaves the covered entry out"
    );
    judge_hidden(seen, same_key);
    assert_eq!(
        seen.judged.len(),
        49,
        "premise: the judged keys are the 48 other keys of the first tenure and the key of the wide fill"
    );
    let fourth = &seen.fourth;
    assert_eq!(
        (
            fourth.outcome,
            fourth.report.cause,
            fourth.report.installed,
            fourth.report.omitted,
            &fourth.lost
        ),
        (MetadataOutcome::Open, None, 49, 1, &Vec::new()),
        "the last load opens at the unit capacity, 48 restored units beside the wide fill's 16, leaves the covered \
         entry out again and serves every judged key: {:?}",
        fourth.report
    );
    let covered = seen.absent.0;
    let storage = capacity_storage();
    let (clock, readings) = ScriptedClock::with_script();
    readings.trusted(FIXTURE_READING.0, FIXTURE_READING.1);
    let asked: Vec<u8> = seen.judged.iter().copied().chain([covered]).collect();
    let world = (&seen.records, &seen.medium);
    let found = || answers(&storage, &asked);
    let started = Host::cold(world, &storage, clock, &[key(covered)], found);
    let leased: Vec<(u8, Option<bool>)> =
        (asked.iter()).map(|&n| (n, Some(n != covered))).collect();
    assert_eq!(
        started,
        (
            true,
            crate::storage::Readiness::Live,
            49,
            vec![false],
            leased
        ),
        "a host that starts over the same record takes the warm source it names and reaches Live with the 49 \
         entries installed; a lookup of each judged key returns a lease, its fencing refuses version 0 of the \
         covered key, and a lookup of that key answers missing"
    );
}

/// A checkpoint entry that the second load leaves out under its coverage, where the second tenure fills another
/// key alone, which takes the entry's unit: the third load reads the entry as superseded, the third tenure removes
/// that fill and acknowledges the wide fill, and the fourth load leaves the entry out again and counts no unit for
/// it. A load that counted the entry's unit beside the wide fill would hold 65 units against the capacity of 64
/// and refuse `Units`.
#[test]
fn a_fill_behind_a_covered_checkpoint_entry_that_a_removed_fill_of_its_unit_hid_is_served() {
    let seen = hidden_entry(49, First::default(), 1, Over::Another(50));
    judge_served_behind_the_removal(&seen, false);
}

/// The same where the second tenure's fill holds the covered entry's own key at version 1, so that the third load
/// reads the checkpoint entry as superseded by its key, whatever slot and unit the fill took.
#[test]
fn a_fill_behind_a_covered_checkpoint_entry_that_a_removed_fill_of_its_key_hid_is_served() {
    let seen = hidden_entry(49, First::default(), 1, Over::Later);
    judge_served_behind_the_removal(&seen, true);
}

/// The first tenure of a history whose hidden entry is an insert of its suffix: it reserves a fill that it never
/// publishes ahead of its first fill, so that its one fill through its suffix lands in the one-unit hole which
/// that reservation leaves, apart from the free run the wide fill takes.
const IN_A_HOLE: First = First {
    hole: true,
    unrecorded: 0,
    removed: None,
    evicts: false,
    after: 1,
    second: 0,
};

/// An entry that the first tenure inserted through its suffix and that the second load leaves out under its
/// coverage, where the second tenure's fill holds the entry's own key at version 1: an insert of a later suffix
/// supersedes the earlier insert by its key, the third tenure removes that fill and acknowledges the wide fill,
/// and the fourth load leaves the entry out again and counts no unit for it.
#[test]
fn a_fill_behind_a_covered_suffix_entry_that_a_removed_fill_of_its_key_hid_is_served() {
    let seen = hidden_entry(48, IN_A_HOLE, 49, Over::Later);
    judge_served_behind_the_removal(&seen, true);
}

/// The same where the second tenure fills another key alone, which takes the suffix entry's unit.
#[test]
fn a_fill_behind_a_covered_suffix_entry_that_a_removed_fill_of_its_unit_hid_is_served() {
    let seen = hidden_entry(48, IN_A_HOLE, 49, Over::Another(50));
    judge_served_behind_the_removal(&seen, false);
}

/// A history of a hidden entry under three clock readings and no coverage. The first tenure publishes a checkpoint
/// of 49 one-unit fills, whose pairs hold one deadline. The second load reads a reading whose earliest bound lies
/// at that deadline and leaves the 49 entries out as expired; its tenure fills key 1 again, which hides the stored
/// entry of key 1 by its key. The third load reads a reading that the contract admits, with its earliest bound one
/// nanosecond below the deadline: it restores the other 48 entries as expired members, which hold their units, and
/// reads the entry of key 1 as superseded. The third tenure removes its fill of key 1 and acknowledges the wide
/// fill. The fourth load reads the third load's reading. The removed fill supersedes nothing, so the entry of key 1
/// restores as an expired member as well: 49 units of expired members beside the wide fill's 16 are 65 against the
/// capacity of 64, and the 16 fit, so the load refuses `Units` with no cause. A host that restarts over the record
/// under that reading holds and drops nothing, and its next start under the second load's reading leaves the 49
/// entries out again and serves the wide fill.
#[test]
fn a_load_under_a_wider_reading_restores_an_expired_entry_that_a_removed_fill_hid_and_refuses_units()
 {
    use super::super::sim_tests::checkpoint_entries;
    use crate::host::fallback::{Fallback, Held, reach_tests::Host};
    ENTRIES.with(|entries| entries.set(2 * UNIT_ENTRIES as u32));
    let storage = capacity_storage();
    let (records, medium, kept) = first_tenure_on(&storage, 49, First::default());
    let record = restart_tests::shard_now(&records);
    let named =
        (record.checkpoint).expect("premise: the first tenure's record names its checkpoint");
    let rows = checkpoint_entries(&storage, &medium, (shard(), named));
    let deadline = rows.first().map_or(0, |row| row.deadline_ns);
    let paired =
        |row: &crate::storage::CaptureEntry| row.lifetime_ms > 0 && row.deadline_ns == deadline;
    assert!(
        kept.len() == 49 && rows.len() == 49 && rows.iter().all(paired),
        "premise: the first tenure's checkpoint holds its 49 fills, each with a present pair of one deadline"
    );
    let place = stored(&storage, (&record, &medium), 1)
        .expect("premise: the first tenure's stored record names key 1");
    let (omitting, wider) = (
        (deadline, deadline + 2_000_000),
        (deadline - 1, deadline + 3_000_000),
    );
    assert!(
        wider.1 - wider.0 <= crate::storage::volume::config::TEST_CLOCK.max_uncertainty_ns,
        "premise: the reading of the third and the fourth load is one the contract admits: {wider:?}"
    );
    let world = (&records, &medium);
    READING.with(|reading| reading.set(omitting));
    let storage = capacity_storage();
    let plan = Warm {
        alone: Some(1),
        ..Warm::default()
    };
    let second = warm_tenure_on(&storage, world, (4, &[]), &[], plan);
    let over = located(&storage, 1);
    READING.with(|reading| reading.set(wider));
    let storage = capacity_storage();
    let plan = Warm {
        removes: Some(1),
        alone: Some(WIDE_KEY),
        ..Warm::default()
    };
    let third = warm_tenure_on(&storage, world, (5, &[]), &[1], plan);
    let wide = located(&storage, WIDE_KEY);
    let behind = restart_tests::shard_now(&records);
    let third_suffix = match third.outcome {
        MetadataOutcome::Open => landed_suffix(&storage, (&behind, &medium)),
        _ => Vec::new(),
    };
    let named_by = |record: &ShardRecord| (record.checkpoint, record.cut, record.ancestry);
    let left = (named_by(&behind), medium.borrow().clone());
    let storage = capacity_storage();
    let fourth = warm_tenure_on(&storage, world, (6, &[]), &[WIDE_KEY], Warm::default());
    let kept_by_fourth = [
        named_by(&restart_tests::shard_now(&records)) == left.0,
        *medium.borrow() == left.1,
    ];
    READING.with(|reading| reading.set(FIXTURE_READING));
    ENTRIES.with(|entries| entries.set(UNIT_ENTRIES as u32));
    let seen = Hidden {
        absent: (1, place),
        second,
        over: (1, over),
        third,
        wide,
        third_suffix,
        fourth,
        judged: vec![WIDE_KEY],
        records,
        medium,
    };
    let second = &seen.second.report;
    assert_eq!(
        (seen.second.outcome, second.installed, second.expired),
        (MetadataOutcome::Open, 0, 49),
        "premise: the second load opens and leaves the 49 entries out as expired"
    );
    judge_hidden(&seen, true);
    assert_eq!(
        (seen.third.report.installed, &seen.third.lost),
        (49, &Vec::new()),
        "premise: the third load restores the 48 other entries as expired members beside the second tenure's \
         fill of key 1, which the tenure serves"
    );
    let fourth = &seen.fourth;
    assert_eq!(
        (
            fourth.outcome,
            fourth.report.cause,
            fourth.report.installed,
            &fourth.lost
        ),
        (
            MetadataOutcome::Unloadable(crate::storage::recovery::LoadRefusal::Units),
            None,
            0,
            &vec![WIDE_KEY]
        ),
        "behind the removal the entry of key 1 restores as an expired member beside the other 48 and the wide \
         fill, and the fourth load refuses the units past the capacity; the wide fill's units fit the capacity, \
         so the refusal names no cause"
    );
    assert_eq!(
        kept_by_fourth, [true; 2],
        "the refused fourth load left the checkpoint, the cut and the suffixes that the shard record names, and \
         every byte of the media, as the third tenure left them"
    );
    let world = (&seen.records, &seen.medium);
    let clock = |reading: (u64, u64)| {
        let (clock, readings) = ScriptedClock::with_script();
        readings.trusted(reading.0, reading.1);
        clock
    };
    let before = restart_tests::shard_now(&seen.records);
    let stored = seen.medium.borrow().clone();
    let (_, ended, cause, fallen) = Host::fallen(world, &capacity_storage(), clock(wider));
    assert_eq!(
        (ended, cause),
        (
            MetadataOutcome::Unloadable(crate::storage::recovery::LoadRefusal::Units),
            None
        ),
        "a host that restarts over the record under the wider reading refuses its load as the fourth tenure did"
    );
    assert!(
        matches!(fallen, Fallback::Held(Held::Cause)),
        "the host's fallback holds on the load's cause and issues no drop: {fallen:?}"
    );
    let held = ShardRecord {
        attempts: before.attempts + 1,
        ..before
    };
    assert_eq!(
        (
            restart_tests::shard_now(&seen.records),
            *seen.medium.borrow() == stored
        ),
        (held, true),
        "behind the hold the record names the checkpoint, the cut and the suffixes it named ahead of the restart \
         and differs by the restart's one attempt alone, and every byte of the media stands"
    );
    let storage = capacity_storage();
    let asked: Vec<u8> = (1..=49).chain([WIDE_KEY]).collect();
    let found = || answers(&storage, &asked);
    let (warm, readiness, installed, _, found) =
        Host::cold(world, &storage, clock(omitting), &[], found);
    let leased: Vec<(u8, Option<bool>)> =
        (asked.iter()).map(|&n| (n, Some(n == WIDE_KEY))).collect();
    assert_eq!(
        (warm, readiness, installed, found),
        (true, crate::storage::Readiness::Live, 1, leased),
        "the next start of the host, under the second load's reading, takes the warm source the record still \
         names, leaves the 49 entries out again and reaches Live with the wide fill installed; a lookup of its \
         key returns a lease, a lookup of each key of the first tenure answers missing, and none ends in another \
         error"
    );
}
