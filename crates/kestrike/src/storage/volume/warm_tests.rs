//! The warm bootstrap over simulated media a running writer left: a named slot's load of the writer's entries,
//! decoded by the slot reader under the relaunched storage's routing, installs on the pool, publishes into the index
//! and commits readiness in one pool-gate hold; restored entries grant nothing until `Live`, fills refuse until then,
//! and every refusal, withdrawal or crash before the commit leaves the media and the predecessor's evidence as they were.

use std::rc::Rc;

use super::super::super::checkpoint::tests::{Inline, slot_image_under};
use super::super::super::config::StorageConfig;
use super::super::super::device::Operation;
use super::super::super::device::sim::{Captured, Media, SimControl, media};
use super::super::super::ledger::EngineBudget;
use super::super::super::lookup::LookupError;
use super::super::super::lookup_tests::lookup;
use super::super::super::portable::{
    ClockContract, ClockOther, ClockReason, ClockScale, Reading, Trust, Untrusted,
};
use super::super::super::publication_tests::{payload, publish};
use super::super::super::publish_tests::key;
use super::super::super::publish_tests::{PAGE, index_config, storage_config, storage_from};
use super::super::super::readiness::{Event, State};
use super::super::super::record::Crc32c;
use super::super::super::recovery::capture_tests::drain;
use super::super::super::recovery::checkpoint::{Chunk, SlotLoad};
use super::super::super::recovery::{CaptureEntry, LoadCause, LoadLimits, LoadRefusal};
use super::super::super::store_tests::shard;
use super::super::super::test_platform::TestPlatform;
use super::super::super::volume_fixture::{
    Device, MEDIA, TestVolume, arena_with, attach_over, fenced, fenced_over, read_back,
};
use super::super::super::{MetadataOutcome, ReadStatus, Registration, ReserveError, Storage};
use super::super::bootstrap_tests::submitted;
use super::super::helpers::PARK;
use super::super::journal_tests::storage_with;
use super::Stage;
use crate::failover::records::CoveragePage;
use crate::index::IndexConfig;
use crate::storage::checkpoint::SlotReader;

/// The storage the writer and each relaunch run: eight slots over one index shard.
pub(super) fn narrow() -> Storage<TestPlatform> {
    storage_with(|_| {})
}

/// A storage of 64 slots over two index shards and records of up to three units, so a slot of its entries spans two
/// data units and two destinations.
fn wide() -> Storage<TestPlatform> {
    two_shards([61, 61])
}

/// Under `PAIR`, each shard of [`two_shards`] receives at most 32 of keys 1 through 44.
const PAIR: (u64, u64) = (0x5eed_0001, 0x5eed_0002);

/// A storage of 64 slots over two index shards of `visible` keys under [`PAIR`], records of up to three units.
fn two_shards(visible: [usize; 2]) -> Storage<TestPlatform> {
    two_shards_with(visible, |_| {})
}

pub(super) fn two_shards_with(
    visible: [usize; 2],
    edit: impl FnOnce(&mut super::super::VolumeConfig),
) -> Storage<TestPlatform> {
    let fills = [4, 4];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&visible, (1, 1), 1)
    };
    let mut volume = super::super::test_volume_with(65 * super::super::super::IO_UNIT, 32, 64);
    edit(&mut volume);
    let config = StorageConfig {
        lease_limit: 16,
        volume,
        body_cap: 3 * super::super::super::IO_UNIT,
        ..storage_config(64)
    };
    let mut storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.install_hasher(crate::index::KeyHasher::with_key_pair(PAIR.0, PAIR.1));
    let placed = |count: u8| {
        let owner = storage.index().unwrap();
        let mut placed = [0usize; 2];
        for n in 1..=count {
            let route = (owner.hasher)
                .route_unpaid(&key(n), &owner.geometry, crate::index::Prefetch::NONE)
                .unwrap();
            placed[route.position()] += 1;
        }
        placed
    };
    assert!(
        placed(44).iter().all(|&count| count <= 32),
        "{:?}",
        placed(44)
    );
    storage.platform.ticks(&[Some(1)]);
    storage
}

/// [`past_a_shard`] writes 62 keys that [`wide_spread`] routes to `full` and one key for the other shard, using
/// storage from [`wide`].
fn past_a_shard(full: usize) -> (Media, Vec<CaptureEntry>) {
    let on = |n: &u8| usize::from(n % 8 >= 4) == full;
    let keyed: Vec<(u8, usize)> = (1..=u8::MAX)
        .filter(on)
        .take(62)
        .chain((1..=u8::MAX).filter(|n| !on(n)).take(1))
        .map(|n| (n, 40))
        .collect();
    let (store, entries, _) = written_keyed(wide, &keyed);
    (store, entries)
}

/// A restored set that routes more keys to an index shard than that shard's own visible limit refuses `Limits` at the
/// marks, before the allocator's hold and any slot install or publication, and keeps the media, though the set fits the
/// pool's slots and the index's total; the same set less one key of that shard opens and serves every key.
#[test]
fn a_restored_set_past_a_shards_visible_limit_refuses_before_any_table_write() {
    for (full, refuses) in [(0, true), (1, true), (0, false), (1, false)] {
        let (store, entries) = past_a_shard(full);
        let held = &entries[usize::from(!refuses)..];
        relaunch_in(
            wide_spread,
            &store,
            &[],
            |storage, _| handed_by_shard(storage, held),
            |storage, volume, control| {
                let limit = storage.index().unwrap().geometry.shards()[full].visible;
                assert_eq!((limit, held.len()), (61, 62 + usize::from(refuses)));
                let before = pristine(storage);
                settle(volume, control);
                if refuses {
                    return refused(
                        storage,
                        volume,
                        control,
                        (MetadataOutcome::Unloadable(LoadRefusal::Limits), before),
                    );
                }
                assert_eq!(
                    volume.metadata_outcome(),
                    MetadataOutcome::Open,
                    "shard {full}"
                );
                live(storage, volume);
                let mut reader = storage.register().unwrap();
                for entry in held {
                    drop(lookup(&mut reader, &entry.key, 4).expect("every restored key maps"));
                }
            },
        );
    }
}

/// Media holding `count` published objects, the writer's captured entries and its free and placeable units.
pub(super) fn written(count: u8) -> (Media, Vec<CaptureEntry>, (u64, u64)) {
    written_in(narrow, count)
}

pub(super) fn written_in(
    make: fn() -> Storage<TestPlatform>,
    count: u8,
) -> (Media, Vec<CaptureEntry>, (u64, u64)) {
    written_bodies(make, &vec![40; usize::from(count)])
}

/// Media holding one published object of `len` body bytes per entry of `lens`, keys from 1, written on `make`'s
/// storage, with the writer's captured entries and its free and placeable units.
fn written_bodies(
    make: fn() -> Storage<TestPlatform>,
    lens: &[usize],
) -> (Media, Vec<CaptureEntry>, (u64, u64)) {
    let keyed: Vec<(u8, usize)> = (1..).zip(lens.iter().copied()).collect();
    written_keyed(make, &keyed)
}

/// For each `(n, len)` in `keyed`, [`written_keyed`] writes `len` body bytes under key `n`.
fn written_keyed(
    make: fn() -> Storage<TestPlatform>,
    keyed: &[(u8, usize)],
) -> (Media, Vec<CaptureEntry>, (u64, u64)) {
    let store = media(MEDIA);
    let storage = make();
    let buffers = arena_with(4, receive_buffers(&storage));
    let mut dev = Device::over(&storage, &buffers, Rc::clone(&store));
    for &(n, len) in keyed {
        drop(publish(&storage, &mut dev, &key(n), &vec![n; len]).unwrap());
        for shard in 0..storage.index().unwrap().geometry.enabled().len() {
            let mut budget = super::super::super::budget::WorkBudget::new(1 << 20);
            storage
                .service_fills(crate::index::ShardIndex(shard), 8, &mut budget)
                .unwrap();
        }
    }
    storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(&storage);
    assert_eq!(entries.len(), keyed.len());
    (store, entries, units(&storage))
}

/// The media, captured entries and units of [`written`] for its two objects, with the fill of key 1 begun at
/// `version` where every fill of [`written`] begins at version 0.
fn written_with_key_one_at(version: u64) -> (Media, Vec<CaptureEntry>, (u64, u64)) {
    written_at(narrow, &[(1, version, 40), (2, 0, 40)])
}

/// Media holding one published object for each `(n, version, len)` of `keyed`, `len` body bytes under key `n` in a
/// fill begun at `version`, written on `make`'s storage, with the writer's captured entries and its free and
/// placeable units.
fn written_at(
    make: fn() -> Storage<TestPlatform>,
    keyed: &[(u8, u64, usize)],
) -> (Media, Vec<CaptureEntry>, (u64, u64)) {
    use super::super::super::publication_tests::DEADLINE;
    use super::super::super::publish_tests::{TRIES, budget};
    use super::super::super::writable_tests::reserve_at;
    let store = media(MEDIA);
    let storage = make();
    let buffers = arena_with(4, receive_buffers(&storage));
    let mut dev = Device::over(&storage, &buffers, Rc::clone(&store));
    for &(n, version, len) in keyed {
        let (key, body) = (key(n), vec![n; len]);
        let version = super::super::super::CacheVersion(version);
        let mut fill = reserve_at(&storage, &key, version, 4, body.len()).unwrap();
        dev.fill(&mut fill, &payload(&key, &body));
        let published = fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget());
        drop(published.unwrap());
        for shard in 0..storage.index().unwrap().geometry.enabled().len() {
            let mut budget = super::super::super::budget::WorkBudget::new(1 << 20);
            storage
                .service_fills(crate::index::ShardIndex(shard), 8, &mut budget)
                .unwrap();
        }
    }
    storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(&storage);
    assert_eq!(entries.len(), keyed.len());
    (store, entries, units(&storage))
}

/// The allocator's free units and its placeable units, in that order, read in one pool-gate hold.
pub(super) fn units(storage: &Storage<TestPlatform>) -> (u64, u64) {
    let pool = storage.live_pool().unwrap();
    let mut access = pool.lock().unwrap();
    let mut tables = access.tables();
    let units = (tables.free_units(), tables.placeable_units());
    access.release();
    units
}

pub(super) fn resident(storage: &Storage<TestPlatform>) -> usize {
    let pool = storage.live_pool().unwrap();
    let access = pool.lock().unwrap();
    let mut access = access;
    let resident = access.tables().state.ledger.resident;
    access.release();
    resident
}

/// The destinations the slot reader routes entries over, more than the index has shards.
const DESTINATIONS: usize = 3;

/// The limits the relaunched storage's slot reader checks entries against.
fn limits(storage: &Storage<TestPlatform>) -> LoadLimits {
    let descriptor = storage.pool().descriptor();
    LoadLimits {
        payload_start: 0,
        payload_end: descriptor.geometry.payload_units(),
        reserve_units: 0,
        slot_count: descriptor.slot_count,
        n_max: 1024,
        record_chunk_len: storage.record.chunk_len(),
        extents: crate::storage::geometry::EXTENT_LIMIT as usize,
        tails: false,
    }
}

/// The load of `entries` a slot reader decodes under `storage`'s hasher and index geometry for the reader session
/// `reader`, with the slot's last unit torn when `tear`.
pub(super) fn decoded(
    storage: &Storage<TestPlatform>,
    entries: &[CaptureEntry],
    reader: u64,
    tear: bool,
) -> SlotLoad {
    let (layout, ck, bytes) = slot_image_under(entries, tear, entries[0].session);
    let whole = super::super::super::checkpoint::READ_LEN;
    let cap = limits(storage).n_max;
    decoded_from(
        storage,
        (&layout, ck, &[]),
        (reader, cap),
        (&bytes, whole, None),
    )
}

/// The load a slot reader decodes under `storage`'s hasher and the fixture's [`limits`] over it with the entry cap
/// `cap` in place of their own, limits with no reserve where an attach's carry its pool's, over [`DESTINATIONS`]
/// destinations,
/// for the reader session `reader` from `prefix`, the bytes of a metadata prefix under `layout`: the checkpoint
/// `named` and, from cut 0, the suffixes of `ancestry`, read in windows of `read_len` bytes. The read that starts at
/// the device byte `unread` fails, and every other read completes whole.
pub(super) fn decoded_from(
    storage: &Storage<TestPlatform>,
    (layout, named, ancestry): (
        &crate::failover::records::Layout,
        crate::failover::records::NamedCheckpoint,
        &[crate::failover::records::Suffix],
    ),
    (reader, cap): (u64, usize),
    (prefix, read_len, unread): (&[u8], u64, Option<u64>),
) -> SlotLoad {
    let index = storage.index().unwrap();
    let limits = LoadLimits {
        n_max: cap,
        ..limits(storage)
    };
    let mut slot = SlotReader::with_read_len(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        layout,
        shard(),
        (named, 0, ancestry),
        reader,
        (limits, &EngineBudget::unlimited()),
        (index.hasher.clone(), DESTINATIONS),
        (read_len, crate::storage::checkpoint::WINDOWS),
    )
    .unwrap();
    while !slot.done() {
        let range = slot
            .next_read()
            .expect("a reader that is not done issues a read");
        let start = range.start() as usize;
        if unread == Some(range.start()) {
            slot.fail_read(range);
        } else {
            slot.complete(range, &prefix[start..start + range.byte_len() as usize]);
        }
    }
    slot.load()
}

/// A load that names `entries` with their fingerprints under `storage`'s hasher, routed to their destinations, as a
/// guard that accepted them would hand it over.
pub(super) fn handed(storage: &Storage<TestPlatform>, entries: Vec<CaptureEntry>) -> SlotLoad {
    let mut shards: Vec<Vec<Chunk>> = vec![Vec::new(); DESTINATIONS];
    for held in printed(storage, &entries) {
        let destination = crate::index::reduce(held.1, DESTINATIONS);
        shards[destination].push(Chunk::holding(&[held]));
    }
    SlotLoad::handed(shards)
}

fn handed_by_shard(storage: &Storage<TestPlatform>, entries: &[CaptureEntry]) -> SlotLoad {
    let count = storage.index().unwrap().geometry.enabled().len();
    let mut shards: Vec<Vec<Chunk>> = vec![Vec::new(); count];
    for held in printed(storage, entries) {
        shards[crate::index::reduce(held.1, count)].push(Chunk::holding(&[held]));
    }
    SlotLoad::handed(shards)
}

/// `entries`, each with its key's routing fingerprint under `storage`'s hasher.
pub(super) fn printed(
    storage: &Storage<TestPlatform>,
    entries: &[CaptureEntry],
) -> Vec<(CaptureEntry, u64)> {
    let index = storage.index().unwrap();
    let printed = entries.iter().map(|entry| {
        let mut words = [0; crate::index::LANES];
        (index.hasher).fingerprints(std::slice::from_ref(&entry.key), &mut words);
        (entry.clone(), words[0])
    });
    printed.collect()
}

/// Takes every entry of `load`'s destinations as one chunk whose entries all carry the first entry's fingerprint.
fn collided(load: &mut SlotLoad) -> Chunk {
    let chunks = load.shards.iter_mut().flat_map(std::mem::take);
    let held: Vec<(CaptureEntry, u64)> = chunks.flat_map(|chunk| chunk.captured()).collect();
    let print = held[0].1;
    let collided: Vec<_> = held.into_iter().map(|(entry, _)| (entry, print)).collect();
    Chunk::holding(&collided)
}

/// Relaunches `store` on a fresh storage whose volume assumes a warm bootstrap of the load `of` builds from the
/// storage and the tenure's session, and runs `body`.
fn relaunch<R>(
    store: &Media,
    of: impl FnOnce(&Storage<TestPlatform>, u64) -> SlotLoad,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl) -> R,
) -> R {
    relaunch_covered(store, &[], of, body)
}

fn relaunch_covered<R>(
    store: &Media,
    covered: &[[u8; 32]],
    of: impl FnOnce(&Storage<TestPlatform>, u64) -> SlotLoad,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl) -> R,
) -> R {
    relaunch_in(narrow, store, covered, of, body)
}

pub(super) fn relaunch_in<R>(
    make: fn() -> Storage<TestPlatform>,
    store: &Media,
    covered: &[[u8; 32]],
    of: impl FnOnce(&Storage<TestPlatform>, u64) -> SlotLoad,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl) -> R,
) -> R {
    relaunch_under(make, store, fenced(covered), of, body)
}

/// An attach asks a receive-write buffer for each fill record of `storage` and one more.
fn receive_buffers(storage: &Storage<TestPlatform>) -> u32 {
    let fills = storage
        .index()
        .unwrap()
        .geometry
        .fills()
        .iter()
        .sum::<usize>();
    (fills as u32 + 1).max(9)
}

/// [`relaunch_in`] under the tenure's fenced coverage `coverage`.
fn relaunch_under<R>(
    make: fn() -> Storage<TestPlatform>,
    store: &Media,
    coverage: std::sync::Arc<super::super::super::cache::coverage::Coverage>,
    of: impl FnOnce(&Storage<TestPlatform>, u64) -> SlotLoad,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl) -> R,
) -> R {
    let storage = make();
    let buffers = arena_with(4, receive_buffers(&storage));
    let (mut volume, control) = attach_over(&storage, &buffers, store).unwrap();
    let load = of(&storage, volume.authority.session().get());
    volume.assume_warm(load, coverage).unwrap();
    PARK.with(|park| park.set(true));
    let result = body(&storage, &mut volume, &control);
    PARK.with(|park| park.set(false));
    result
}

/// One tick of `volume`, after which the parked helpers release the terminals of the jobs they ran, so the next tick
/// adopts them and a conversion spans at least one tick.
pub(in crate::storage::volume) fn tick<D: super::super::super::device::Disk>(
    volume: &mut super::super::Volume<'_, '_, TestPlatform, D>,
    control: &SimControl,
) {
    let mut out = Vec::with_capacity(16);
    control.tick(64);
    let _ = volume.poll_storage(0, &mut out);
    if let Some((ran, released)) = volume
        .metadata
        .helpers
        .as_mut()
        .and_then(|helpers| helpers.parked())
    {
        released.extend(ran.drain(..));
    }
}

/// The warm bootstrap's stage, `None` before it staged.
pub(super) fn stage(volume: &TestVolume<'_, '_>) -> Option<Stage> {
    volume.metadata.warm.as_ref().map(|warm| warm.stage)
}

/// Ticks `volume` until its warm bootstrap reaches `at`, and fails after 64 ticks.
pub(super) fn reach(volume: &mut TestVolume<'_, '_>, control: &SimControl, at: Stage) {
    for _ in 0..64 {
        if stage(volume) == Some(at) {
            return;
        }
        tick(volume, control);
    }
    panic!(
        "the warm bootstrap never reached {at:?}: {:?}",
        stage(volume)
    );
}

/// Ticks `volume` until its readiness leaves `Detached` and `Loading`, or 64 ticks pass.
pub(super) fn settle(volume: &mut TestVolume<'_, '_>, control: &SimControl) {
    for _ in 0..64 {
        if !volume.readiness().initializing() {
            return;
        }
        tick(volume, control);
    }
}

/// Each lane's install merge and the pairs each destination published.
fn progress(volume: &TestVolume<'_, '_>) -> (Vec<super::Merge>, Vec<usize>) {
    let warm = volume.metadata.warm.as_ref().unwrap();
    (warm.merges.clone(), warm.published.clone())
}

/// The lanes `storage`'s warm bootstrap splits over and the index geometry its publication groups follow.
fn split(storage: &Storage<TestPlatform>) -> (usize, &crate::index::ValidatedIndex) {
    let index = storage.index().unwrap();
    (storage.recovery.helpers as usize, &index.geometry)
}

/// The stages before the commit lands, in their order.
const STAGES: [Stage; 6] = [
    Stage::Convert,
    Stage::Mark,
    Stage::Hold,
    Stage::Install,
    Stage::Publish,
    Stage::Commit,
];

pub(super) fn writes(control: &SimControl) -> usize {
    submitted(control, Operation::Write).len()
}

/// Serves `key(n)` at `Live` and returns the delivered bytes.
pub(super) fn served<'s>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut TestVolume<'s, '_>,
    control: &SimControl,
    n: u8,
) -> Vec<u8> {
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(n), 4).expect("served at Live");
    let delivered = read_back(volume, control, &lease);
    assert_eq!(delivered.status, ReadStatus::Complete, "key {n}");
    delivered.bytes
}

/// The bytes a read of `key` through `reader` delivers, or `None` where the key reads missing. Any other refusal of
/// the lookup and a read that does not complete fail the test.
pub(super) fn read_or_miss<'s, D: super::super::super::device::Disk>(
    reader: &mut Registration<'s, TestPlatform>,
    volume: &mut super::super::Volume<'s, '_, TestPlatform, D>,
    control: &SimControl,
    key: &[u8; 32],
) -> Option<Vec<u8>> {
    match lookup(reader, key, 4) {
        Ok(lease) => {
            let delivered = read_back(volume, control, &lease);
            assert_eq!(delivered.status, ReadStatus::Complete);
            Some(delivered.bytes)
        }
        Err(LookupError::Missing) => None,
        Err(refused) => panic!("{refused:?}"),
    }
}

/// Brings a loaded volume to `Live` through replay of its restored rows; a load that restored none is live at once.
pub(super) fn replayed<D: super::super::super::device::Disk>(
    storage: &Storage<TestPlatform>,
    volume: &mut super::super::Volume<'_, '_, TestPlatform, D>,
) {
    assert_eq!(storage.feed_contract(), volume.storage().feed_contract());
    match crate::storage::store_tests::replay_fixture(volume) {
        Ok(State::Replaying) => assert_eq!(volume.complete_replay(), Ok(State::Live)),
        Ok(State::Live) => assert_eq!(
            volume.metadata.warm.as_ref().map(|warm| warm.rows()),
            Some(0)
        ),
        began => panic!("{began:?}"),
    }
}

pub(super) fn live<D: super::super::super::device::Disk>(
    storage: &Storage<TestPlatform>,
    volume: &mut super::super::Volume<'_, '_, TestPlatform, D>,
) {
    replayed(storage, volume);
    storage.readiness.opened();
    volume.replaced();
}

pub(super) fn first_publish<D: super::super::super::device::Disk>(
    storage: &Storage<TestPlatform>,
    volume: &mut super::super::Volume<'_, '_, TestPlatform, D>,
) -> u64 {
    use crate::storage::{FillHold, HeldCause};
    let free = units(storage).0;
    storage.readiness.opened();
    let left = match volume.fills_held() {
        Some(FillHold {
            cause: HeldCause::LeftOut,
            units,
        }) => Some(units),
        Some(FillHold {
            cause: HeldCause::Unit,
            ..
        }) => None,
        None => Some(0),
        held => panic!("behind the log's open the volume holds {held:?}"),
    };
    volume.replaced();
    assert_eq!(volume.fills_held(), None, "the first Publish ends the hold");
    let returned = units(storage).0 - free;
    if let Some(left) = left {
        assert_eq!(
            returned, left,
            "the first Publish returns the units the volume reported as left out"
        );
    }
    returned
}

/// A `Live` volume over restored bindings submits no metadata write: the warm load requires the tenure's suffix, so an
/// invalidation of a restored key refuses `History` before the log opens, 96 polls stage no root block or checkpoint
/// unit, and the metadata stays open.
#[test]
fn a_live_warm_volume_writes_no_metadata_block() {
    let (store, entries, _) = written(3);
    relaunch(
        &store,
        |storage, reader| decoded(storage, &entries, reader, false),
        |storage, volume, control| {
            settle(volume, control);
            live(storage, volume);
            assert_eq!(volume.readiness(), State::Live);
            let metadata =
                volume.metadata.area.layout().metadata_units * super::super::super::IO_UNIT as u64;
            let prefix = |control: &SimControl| {
                submitted(control, Operation::Write)
                    .into_iter()
                    .filter(|(_, start)| *start < metadata)
                    .count()
            };
            let before = prefix(control);
            assert_eq!(
                super::super::super::attempt_tests::invalidate(storage, &key(1)).err(),
                Some(super::super::super::InvalidateError::History)
            );
            for _ in 0..96 {
                tick(volume, control);
            }
            assert_eq!(
                prefix(control),
                before,
                "a Live volume submits no metadata write"
            );
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(volume.readiness(), State::Live);
            assert!(
                volume.metadata.commands[super::super::metadata::JOURNAL].is_none(),
                "no journal block is staged"
            );
        },
    );
}

/// A warm bootstrap opens with every restored entry refusing its grant until `Live`, then serves each entry's exact
/// bytes; the allocator holds exactly the restored extents, so its free and placeable units equal the writer's, and
/// the attempt writes no device unit. A withdrawal after `Live` refuses the grants again.
#[test]
fn a_recovered_entry_misses_before_live_and_serves_exact_bytes_at_live() {
    let (store, entries, writer) = written(3);
    relaunch(
        &store,
        |storage, reader| decoded(storage, &entries, reader, false),
        |storage, volume, control| {
            settle(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(volume.readiness(), State::Loaded);
            assert_eq!(writes(control), 0, "the warm path writes no device unit");
            assert_eq!(
                units(storage),
                writer,
                "the allocator holds exactly the restored extents"
            );
            assert_eq!(resident(storage), 3);
            let mut reader = storage.register().unwrap();
            assert!(
                matches!(lookup(&mut reader, &key(1), 4), Err(LookupError::Contended)),
                "no grant at Loaded"
            );
            assert_eq!(
                volume.begin_replay(storage.feed_contract(), 0),
                Ok(State::Replaying)
            );
            assert!(
                matches!(lookup(&mut reader, &key(1), 4), Err(LookupError::Contended)),
                "no grant while replay runs"
            );
            assert_eq!(volume.complete_replay(), Ok(State::Live));
            let report = volume.recovery_report();
            let readiness = report.phase(super::super::report::RecoveryPhase::RetainedReadiness);
            assert_eq!(
                readiness.rows, 3,
                "the report counts the restored rows at Live"
            );
            for n in 1..=3 {
                assert_eq!(
                    served(storage, volume, control, n),
                    [&key(n)[..4], &[n; 40][..]].concat()
                );
            }
            assert_eq!(storage.withdraw(), State::Withheld);
            assert!(
                matches!(lookup(&mut reader, &key(1), 4), Err(LookupError::Contended)),
                "no grant after the withdrawal"
            );
        },
    );
}

#[test]
fn a_complete_read_counts_earlier_over_a_recovered_record_and_not_over_the_reader_s_own() {
    use super::sim_tests::SUFFIX_LIMITS;
    use crate::failover::records::Suffix;
    let counted = |volume: &TestVolume<'_, '_>| {
        let reads = volume.report();
        (reads.complete, reads.complete_earlier)
    };
    let fills = |storage: &Storage<TestPlatform>| {
        let mut budget = super::super::super::budget::WorkBudget::new(1 << 20);
        storage
            .service_fills(crate::index::ShardIndex(0), 8, &mut budget)
            .unwrap();
    };
    let store = media(MEDIA);
    let buffers = arena_with(4, 9);
    let entries = {
        let writer = narrow();
        let mut dev = Device::over(&writer, &buffers, Rc::clone(&store));
        drop(publish(&writer, &mut dev, &key(1), &[1; 40]).unwrap());
        fills(&writer);
        served(&writer, &mut dev.volume, &dev.control, 1);
        assert_eq!(counted(&dev.volume), (1, 0), "the writer's own record");
        writer.start_capture(1024, true, 1024).unwrap();
        drain(&writer)
    };
    let storage = narrow();
    let buffers = arena_with(4, 9);
    let (mut volume, control) = attach_over(&storage, &buffers, &store).unwrap();
    let own = Suffix {
        session: volume.authority.session().get(),
        start: 0,
        certified: 0,
        end: 8,
    };
    let load = handed(&storage, entries);
    volume.assume_warm(load, fenced(&[])).unwrap();
    PARK.with(|park| park.set(true));
    settle(&mut volume, &control);
    PARK.with(|park| park.set(false));
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    live(&storage, &mut volume);
    let layout = super::super::super::volume_fixture::prefix_layout(&storage);
    let open = (SUFFIX_LIMITS, &layout);
    let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), open, own, 0));
    assert_eq!(opened, Ok(true), "the warm tenure's suffix opens");
    let mut dev = Device { volume, control };
    drop(publish(&storage, &mut dev, &key(9), &[9; 40]).unwrap());
    fills(&storage);
    assert_eq!(counted(&dev.volume), (0, 0));
    served(&storage, &mut dev.volume, &dev.control, 9);
    assert_eq!(counted(&dev.volume), (1, 0), "the warm volume's own fill");
    served(&storage, &mut dev.volume, &dev.control, 1);
    assert_eq!(counted(&dev.volume), (2, 1), "the writer's record");
}

/// A fill reservation at every stage of the warm bootstrap, the commit's own tick included, refuses
/// `Bootstrapping` and changes no table, and no payload write is submitted; the first reservation after `Live`
/// succeeds and takes no unit a restored extent holds.
#[test]
fn a_reservation_at_every_warm_stage_refuses_and_writes_nothing() {
    let (store, entries, writer) = written(3);
    relaunch(
        &store,
        |storage, reader| decoded(storage, &entries, reader, false),
        |storage, volume, control| {
            let mut seen = Vec::new();
            while volume.readiness().initializing() {
                if let Some(at) = stage(volume)
                    && seen.last() != Some(&at)
                {
                    seen.push(at);
                }
                let before = (units(storage), resident(storage));
                let mut budget = super::super::super::budget::WorkBudget::new(1 << 20);
                let reserved = storage.reserve(Some(0), Some(100), &mut budget);
                assert_eq!(
                    reserved.err(),
                    Some(ReserveError::Bootstrapping),
                    "{:?}",
                    stage(volume)
                );
                assert_eq!(
                    (units(storage), resident(storage)),
                    before,
                    "{:?}",
                    stage(volume)
                );
                tick(volume, control);
                assert!(seen.len() < 16, "the load ends");
            }
            assert_eq!(seen, STAGES, "every stage ran under a refused reservation");
            assert_eq!(writes(control), 0);
            replayed(storage, volume);
            let mut budget = super::super::super::budget::WorkBudget::new(1 << 20);
            assert_eq!(
                storage.reserve(Some(0), Some(100), &mut budget).err(),
                Some(ReserveError::Bootstrapping),
                "at Live a reservation refuses until the tenure's suffix log opens"
            );
            assert_eq!(writes(control), 0);
            let tail = crate::storage::FillHold {
                cause: crate::storage::HeldCause::Tail,
                units: units(storage).0,
            };
            assert_eq!(
                volume.fills_held(),
                Some(tail),
                "the volume reports every unit outside the restored entries held for the tail"
            );
            storage.readiness.opened();
            assert_eq!(volume.fills_held(), None, "the log's open ends the hold");
            let reservation = storage
                .reserve(Some(0), Some(100), &mut budget)
                .expect("fills open behind the log's open");
            let (start, len) = (
                reservation.locator().start_unit(),
                u64::from(reservation.locator().len_units()),
            );
            let taken = |entry: &CaptureEntry| {
                let locator = super::ExtentLocator::from_bits(entry.extents[0]);
                let held =
                    locator.start_unit()..locator.start_unit() + u64::from(locator.len_units());
                held.start < start + len && start < held.end
            };
            assert!(
                !entries.iter().any(taken),
                "the fill takes no restored unit"
            );
            assert_eq!(units(storage).0, writer.0 - len);
        },
    );
}

/// A load decoded from the writer's entries.
fn whole(entries: &[CaptureEntry]) -> impl FnOnce(&Storage<TestPlatform>, u64) -> SlotLoad + '_ {
    move |storage, reader| decoded(storage, entries, reader, false)
}

/// `entry` copied under `key(n)` and slot `slot`, at incarnation 1.
fn named(entry: &CaptureEntry, n: u8, slot: u64) -> CaptureEntry {
    CaptureEntry {
        key: key(n),
        allocation: slot << 32 | 1,
        ..entry.clone()
    }
}

/// Asserts that the attempt ended before its commit with `outcome`, the pool as the relaunch found it and no device
/// command past the root gate, and that a stale `LoadComplete` reopens nothing.
fn refused(
    storage: &Storage<TestPlatform>,
    volume: &TestVolume<'_, '_>,
    control: &SimControl,
    (outcome, before): (MetadataOutcome, (u64, u64)),
) {
    assert_eq!(volume.metadata_outcome(), outcome);
    assert_eq!(volume.readiness(), State::Withheld);
    assert_eq!(
        (units(storage), resident(storage)),
        (before, 0),
        "no table write"
    );
    assert_eq!(
        past_the_root_gate(volume, control),
        0,
        "no device command past the root gate"
    );
    assert_eq!(
        storage.readiness.apply(Event::LoadComplete),
        Ok(State::Withheld)
    );
}

/// The device byte ranges of the root gate's two probes under `volume`'s metadata area, slot A's then slot B's: one
/// block of the area's block length at the slot's block index.
pub(super) fn root_probes<D: super::super::super::device::Disk>(
    volume: &super::super::Volume<'_, '_, TestPlatform, D>,
) -> [(u64, u32); 2] {
    use crate::storage::Slot;
    let unit = volume.metadata.area.layout().unit;
    [Slot::A, Slot::B].map(|slot| (slot.block() * u64::from(unit), unit))
}

/// The events of `control`'s capture past the root gate: every event but the two probes of [`root_probes`] that a
/// warm bootstrap issues before its load, and their completions.
pub(super) fn past_the_root_gate<D: super::super::super::device::Disk>(
    volume: &super::super::Volume<'_, '_, TestPlatform, D>,
    control: &SimControl,
) -> usize {
    past_the_probes(&control.capture().events, root_probes(volume))
}

/// The events of `events` other than the root gate's probes and their completions. A read is a slot's probe when its
/// range is that slot's of `probes` and no earlier read took it, so a second read of a slot, a read inside the root
/// area of another start or length, and a write over a root block each count, with their completions.
fn past_the_probes(events: &[Captured], probes: [(u64, u32); 2]) -> usize {
    let mut unread = probes.map(Some);
    let mut tokens = Vec::new();
    let past = events.iter().filter(|event| match event {
        Captured::Submitted {
            token,
            operation: Operation::Read,
            device,
            ..
        } => {
            let range = Some((device.start(), device.byte_len()));
            match unread.iter_mut().find(|probe| **probe == range) {
                Some(probe) => {
                    *probe = None;
                    tokens.push(*token);
                    false
                }
                None => true,
            }
        }
        Captured::Submitted { .. } => true,
        Captured::Delivered { token, .. } => match tokens.iter().position(|probe| probe == token) {
            Some(at) => {
                tokens.swap_remove(at);
                false
            }
            None => true,
        },
    });
    past.count()
}

/// The root-gate filter leaves out one read of each probe's range and its completion, and counts every other event:
/// a second read of a slot, a read of a slot's start that runs past its block, a read of another block of the root
/// area, a write over a root block, and the completion of each.
#[test]
fn the_root_gate_filter_leaves_out_one_probe_of_each_slot_and_counts_every_other_event() {
    use super::super::super::device::{CommandToken, DeviceRange, DeviceStatus};
    let unit = super::super::super::IO_UNIT as u32;
    let probes = [(0, unit), (u64::from(unit), unit)];
    let [a, b] = probes;
    let run = |commands: &[(Operation, (u64, u32))]| {
        let mut events = Vec::new();
        for (at, &(operation, (start, len))) in commands.iter().enumerate() {
            let token = CommandToken::from_raw(at as u64);
            events.push(Captured::Submitted {
                token,
                operation,
                device: DeviceRange::new(start, len).unwrap(),
                host: 0,
                ordinal: at as u64,
            });
            events.push(Captured::Delivered {
                token,
                status: DeviceStatus::Kernel(len as i32),
            });
        }
        past_the_probes(&events, probes)
    };
    let read = |range| (Operation::Read, range);
    for (case, commands, past) in [
        ("the two probes", vec![read(a), read(b)], 0),
        ("slot B's probe first", vec![read(b), read(a)], 0),
        ("slot A read twice", vec![read(a), read(a)], 2),
        ("a third read of slot A", vec![read(a), read(b), read(a)], 2),
        (
            "a probe past its block",
            vec![read(a), read((b.0, 2 * unit))],
            2,
        ),
        (
            "another block of the root area",
            vec![read(a), read((2 * b.0, unit))],
            2,
        ),
        (
            "a write over root A",
            vec![(Operation::Write, a), read(b)],
            2,
        ),
        (
            "a slot read",
            vec![read(a), read(b), read((9 * b.0, unit))],
            2,
        ),
    ] {
        assert_eq!(run(&commands), past, "{case}");
    }
}

/// The free and placeable units of the relaunched pool before any load.
fn pristine(storage: &Storage<TestPlatform>) -> (u64, u64) {
    units(storage)
}

/// A withdrawal at every stage before the commit ends the attempt `Withheld`, whether the tick's stop check or the
/// stage's own read under the pool gate or a publisher's read of the word observes it: no later hold writes a table and
/// no lane's install or publication cursor moves, so the
/// allocator's units and the installed slots stay as the withdrawal found them and every installed slot keeps its
/// extent; the commit never lands, a stale `LoadComplete` changes nothing, and nothing is written to the device.
#[test]
fn a_withdrawal_at_every_warm_stage_ends_withheld_and_frees_no_extent() {
    let (store, entries, _) = written(3);
    for at in STAGES {
        relaunch(&store, whole(&entries), |storage, volume, control| {
            reach(volume, control, at);
            let before = (units(storage), resident(storage));
            let cursors = progress(volume);
            assert_eq!(storage.withdraw(), State::Withheld, "{at:?}");
            // A withdrawal landing after a tick's stop check: the stage itself reads `Withheld` under the gate.
            for _ in 0..4 {
                volume.warm_step();
            }
            for _ in 0..8 {
                tick(volume, control);
            }
            assert_eq!(volume.readiness(), State::Withheld, "{at:?}");
            assert_ne!(volume.metadata_outcome(), MetadataOutcome::Open, "{at:?}");
            assert_eq!(
                (units(storage), resident(storage)),
                before,
                "{at:?}: no table write after the withdrawal"
            );
            assert_eq!(
                progress(volume),
                cursors,
                "{at:?}: no install or index publication after the withdrawal"
            );
            assert_eq!(
                storage.readiness.apply(Event::LoadComplete),
                Ok(State::Withheld),
                "{at:?}"
            );
            assert!(
                volume
                    .metadata
                    .helpers
                    .as_ref()
                    .is_none_or(|helpers| !helpers.accepting()),
                "{at:?}: the conversions are cancelled"
            );
            assert_eq!(writes(control), 0, "{at:?}");
        });
    }
}

/// A crash at every stage before the commit leaves the media byte for byte as the writer left it, and the next
/// relaunch loads the same entries warm and serves them.
#[test]
fn a_crash_at_every_warm_stage_relaunches_to_the_same_set() {
    let (store, entries, writer) = written(3);
    let image = store.borrow().clone();
    for at in STAGES {
        relaunch(&store, whole(&entries), |_, volume, control| {
            reach(volume, control, at)
        });
        assert!(
            *store.borrow() == image,
            "{at:?}: the crashed attempt wrote nothing"
        );
        relaunch(&store, whole(&entries), |storage, volume, control| {
            settle(volume, control);
            assert_eq!(units(storage), writer, "{at:?}");
            live(storage, volume);
            assert_eq!(
                served(storage, volume, control, 2),
                [&key(2)[..4], &[2; 40][..]].concat()
            );
        });
    }
}

/// A conversion that panics on its helper closes the attempt `MetadataFailed` with no device command, which keeps the
/// media as recovery evidence, and a relaunch over the same media loads warm.
#[test]
fn a_conversion_panic_closes_the_attempt_and_a_relaunch_loads_warm() {
    let (store, entries, _) = written(3);
    super::PANIC.with(|panic| panic.set(true));
    relaunch(&store, whole(&entries), |storage, volume, control| {
        let before = pristine(storage);
        settle(volume, control);
        assert_eq!(volume.readiness(), State::Closed);
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::MetadataFailed);
        assert!(
            volume.warm_decided(),
            "a failure after the stage decides the account"
        );
        assert_eq!((units(storage), resident(storage)), (before, 0));
        assert_eq!(
            past_the_root_gate(volume, control),
            0,
            "no device command past the root gate"
        );
    });
    super::PANIC.with(|panic| panic.set(false));
    relaunch(&store, whole(&entries), |storage, volume, control| {
        settle(volume, control);
        live(storage, volume);
        assert_eq!(
            served(storage, volume, control, 1),
            [&key(1)[..4], &[1; 40][..]].concat()
        );
    });
}

/// A slot whose entries overlap gets the guard's refusal, and the attempt ends `Unloadable(Overlap)` with no table
/// write and no device command; the same media relaunched with the writer's own load serves.
#[test]
fn a_guard_refused_load_installs_nothing_and_keeps_the_media() {
    let (store, mut entries, _) = written(3);
    let mut planted = entries.clone();
    planted.push(named(&entries[0], 9, 7));
    relaunch(
        &store,
        |storage, reader| {
            let load = decoded(storage, &planted, reader, false);
            assert_eq!(load.verdict, Err(LoadRefusal::Overlap));
            load
        },
        |storage, volume, control| {
            let before = pristine(storage);
            settle(volume, control);
            refused(
                storage,
                volume,
                control,
                (MetadataOutcome::Unloadable(LoadRefusal::Overlap), before),
            );
        },
    );
    entries.sort_by_key(|entry| entry.key);
    relaunch(&store, whole(&entries), |storage, volume, control| {
        settle(volume, control);
        live(storage, volume);
        assert_eq!(
            served(storage, volume, control, 3),
            [&key(3)[..4], &[3; 40][..]].concat()
        );
    });
}

/// Two restored extents sharing a unit, in a load no guard judged, fail the held bitmap on their helpers, and the
/// attempt ends `Unloadable(Overlap)` before the allocator's hold.
#[test]
fn an_overlapping_restored_extent_refuses_before_any_table_write() {
    let (store, entries, _) = written(3);
    let mut planted = entries.clone();
    planted.push(named(&entries[0], 9, 7));
    relaunch(
        &store,
        |storage, _| handed(storage, planted),
        |storage, volume, control| {
            let before = pristine(storage);
            settle(volume, control);
            refused(
                storage,
                volume,
                control,
                (MetadataOutcome::Unloadable(LoadRefusal::Overlap), before),
            );
        },
    );
}

/// Two restored entries naming one slot over disjoint extents install the first and refuse the second `NotFree`, so
/// the attempt ends `Unloadable(Slot)` before the commit: the readiness never reads `Loaded`, and the installed slot
/// keeps its extent.
#[test]
fn a_duplicate_slot_ends_the_attempt_before_commit() {
    let (store, entries, _) = written(3);
    let mut planted = entries.clone();
    let mut twin = named(&entries[0], 9, 0);
    twin.allocation = entries[0].allocation;
    twin.extents = vec![super::ExtentLocator::new(8, 1).unwrap().bits()];
    planted.push(twin);
    relaunch(
        &store,
        |storage, _| handed(storage, planted),
        |storage, volume, control| {
            settle(volume, control);
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Unloadable(LoadRefusal::Slot)
            );
            assert_eq!(volume.readiness(), State::Withheld);
            assert!(resident(storage) >= 1, "the installed slots stay");
            assert_eq!(units(storage).0, 9 - 4, "every restored extent stays held");
            assert_eq!(
                storage.readiness.apply(Event::LoadComplete),
                Ok(State::Withheld)
            );
            assert_eq!(writes(control), 0);
        },
    );
}

/// A slot two ascending entries name refuses in the install tick that reaches it, whether one destination's run holds
/// both entries or two destinations' runs hold one each: the entries of lower rank in the window stay resident, the
/// refused entry's run keeps it and the marked entries behind it, the attempt ends `Unloadable(Slot)` before the
/// commit with every restored extent held, and no device command is issued.
#[test]
fn a_slot_two_ascending_entries_name_refuses_in_the_tick_that_reaches_it() {
    let (store, entries, _) = written(3);
    assert!(entries.is_sorted_by_key(CaptureEntry::slot));
    let mut twin = named(&entries[0], 9, 0);
    twin.allocation = entries[0].allocation;
    twin.extents = vec![super::ExtentLocator::new(8, 1).unwrap().bits()];
    let planted = [
        entries[0].clone(),
        twin,
        entries[1].clone(),
        entries[2].clone(),
    ];
    // One run holds the twin behind its slot's first entry, then the twin alone is a second destination's run.
    for (apart, installed) in [(false, 1), (true, 3)] {
        relaunch(
            &store,
            |storage, _| {
                let mut held = printed(storage, &planted);
                let shards = match apart {
                    false => vec![vec![Chunk::holding(&held)]],
                    true => {
                        let twin = held.remove(1);
                        vec![vec![Chunk::holding(&[twin])], vec![Chunk::holding(&held)]]
                    }
                };
                SlotLoad::handed(shards)
            },
            |storage, volume, control| {
                reach(volume, control, Stage::Install);
                let warm = volume.metadata.warm.as_ref().unwrap();
                let runs: Vec<(usize, usize)> = (warm.converted.iter())
                    .map(|converted| (converted.placed.len(), converted.late.len()))
                    .collect();
                let expected: &[(usize, usize)] = if apart { &[(3, 0), (1, 0)] } else { &[(4, 0)] };
                assert_eq!(runs, expected, "the slot's first entry leads the first run");
                tick(volume, control);
                assert_eq!(
                    volume.metadata_outcome(),
                    MetadataOutcome::Unloadable(LoadRefusal::Slot),
                    "apart {apart}"
                );
                assert_eq!(volume.readiness(), State::Withheld);
                assert_eq!(resident(storage), installed, "apart {apart}");
                let taken: &[usize] = if apart { &[3, 0, 0, 0] } else { &[1, 0] };
                assert_eq!(progress(volume).0[0].taken, taken, "apart {apart}");
                assert_eq!(units(storage).0, 9 - 4, "every restored extent stays held");
                assert_eq!(writes(control), 0);
            },
        );
    }
}

/// A slot two late entries of one run name refuses at the second in the install tick that reaches it: the first stays
/// resident, the late run keeps the second and the ascending run keeps the entry the window had marked, the attempt
/// ends `Unloadable(Slot)` before the commit with every restored extent held, and no device command is issued.
#[test]
fn a_slot_two_late_entries_name_refuses_at_the_second() {
    let (store, entries, _) = written(3);
    assert!(entries.is_sorted_by_key(CaptureEntry::slot));
    let mut twin = named(&entries[0], 9, 0);
    twin.allocation = entries[0].allocation;
    twin.extents = vec![super::ExtentLocator::new(8, 1).unwrap().bits()];
    let planted = [
        entries[2].clone(),
        entries[0].clone(),
        twin,
        entries[1].clone(),
    ];
    relaunch(
        &store,
        |storage, _| SlotLoad::handed(vec![vec![Chunk::holding(&printed(storage, &planted))]]),
        |storage, volume, control| {
            reach(volume, control, Stage::Install);
            let converted = &volume.metadata.warm.as_ref().unwrap().converted[0];
            assert_eq!((converted.placed.len(), converted.late.len()), (1, 3));
            tick(volume, control);
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Unloadable(LoadRefusal::Slot)
            );
            assert_eq!(volume.readiness(), State::Withheld);
            assert_eq!(resident(storage), 1);
            assert_eq!(progress(volume).0[0].taken, [0, 1]);
            assert_eq!(units(storage).0, 9 - 4, "every restored extent stays held");
            assert_eq!(writes(control), 0);
        },
    );
}

/// A late entry's refusal stops the tick: a later piece's late entry below the bound stays uninstalled, each run keeps
/// the entries the tick did not install, and the attempt ends `Unloadable(Slot)` with every restored extent held.
#[test]
fn a_refused_late_entry_stops_the_tick_before_a_later_run_installs() {
    let (store, entries, _) = written(4);
    assert!(entries.is_sorted_by_key(CaptureEntry::slot));
    let mut twin = named(&entries[0], 9, 0);
    twin.allocation = entries[0].allocation;
    twin.extents = vec![super::ExtentLocator::new(8, 1).unwrap().bits()];
    // The first piece's late entries name one slot twice; the second piece's late entry lies below the same bound.
    let first = [entries[2].clone(), entries[0].clone(), twin];
    let second = [entries[3].clone(), entries[1].clone()];
    relaunch(
        &store,
        |storage, _| {
            let chunk = |planted: &[CaptureEntry]| vec![Chunk::holding(&printed(storage, planted))];
            SlotLoad::handed(vec![chunk(&second), chunk(&first)])
        },
        |storage, volume, control| {
            reach(volume, control, Stage::Install);
            let warm = volume.metadata.warm.as_ref().unwrap();
            let runs: Vec<(usize, usize)> = (warm.converted.iter())
                .map(|converted| (converted.placed.len(), converted.late.len()))
                .collect();
            assert_eq!(runs, [(1, 2), (1, 1)], "the twins' piece leads");
            tick(volume, control);
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Unloadable(LoadRefusal::Slot)
            );
            assert_eq!(volume.readiness(), State::Withheld);
            assert_eq!(resident(storage), 1, "the later piece's late entry waits");
            assert_eq!(progress(volume).0[0].taken, [0, 1, 0, 0]);
            assert_eq!(units(storage).0, 9 - 5, "every restored extent stays held");
            assert_eq!(writes(control), 0);
        },
    );
}

/// A lane's range of a run holds exactly the entries whose slots the lane holds, its first and last slots included,
/// over a run ascending by slot and over a run ordered by lane whose slots descend within each lane.
#[test]
fn a_lane_takes_the_entries_of_its_slot_range_from_a_run() {
    let placed = |slot: u32| super::Placed {
        slot,
        expires_at_s: 0,
        locator: super::ExtentLocator::new(0, 1).unwrap(),
        chunk: 0,
        at: 0,
        print: 0,
    };
    let slots = |run: &[super::Placed]| run.iter().map(|placed| placed.slot).collect::<Vec<_>>();
    let ascending = [0, 127, 128, 255, 256, 383].map(placed);
    let by_lane = [127, 0, 255, 128, 383, 256].map(placed);
    for (lane, held) in [[0, 127], [128, 255], [256, 383]].into_iter().enumerate() {
        let range = (lane * 128, (lane + 1) * 128);
        assert_eq!(slots(super::within(&ascending, range)), held);
        assert_eq!(slots(super::within(&by_lane, range)), [held[1], held[0]]);
    }
    assert_eq!(super::within(&ascending, (384, 512)), []);
}

/// Two restored keys with the same fingerprint in one destination cause `Collided` before any table write, including
/// when conversion splits their chunks into separate pieces.
#[test]
fn a_fingerprint_collision_ends_collided_before_any_table_write() {
    let (store, entries, _) = written(2);
    for (split, at) in [(false, 0), (true, 0), (false, DESTINATIONS - 1)] {
        relaunch(
            &store,
            |storage, _| {
                let mut load = handed(storage, entries.clone());
                let collided = collided(&mut load);
                load.shards[at] = if split {
                    let entries = collided.captured().into_iter();
                    entries.map(|pair| Chunk::holding(&[pair])).collect()
                } else {
                    vec![collided]
                };
                load
            },
            |storage, volume, control| {
                let before = pristine(storage);
                assert!(
                    before.0 > 0 && resident(storage) == 0,
                    "the relaunch finds an empty pool"
                );
                let own = printed(storage, &entries);
                assert!(
                    own[0].1 != own[1].1 && own[0].0.key != own[1].0.key,
                    "the two keys and their own fingerprints differ"
                );
                reach(volume, control, Stage::Mark);
                let warm = volume.metadata.warm.as_ref().expect("staged");
                let pieces = (warm.converted.iter()).filter(|piece| piece.destination == at);
                assert!(
                    !split || pieces.count() > 1,
                    "destination 0 lands in two pieces"
                );
                assert!(
                    at == 0 || at >= warm.split.lanes,
                    "a later round deals destination {at}"
                );
                let cursors = progress(volume);
                settle(volume, control);
                refused(
                    storage,
                    volume,
                    control,
                    (MetadataOutcome::Collided, before),
                );
                // The pool's units and resident count would also read as before after an install that was
                // undone. The stage only advances and the cursors and the count only rise, so these hold
                // only when the allocator's hold and the install never ran.
                let warm = volume.metadata.warm.as_ref().expect("staged");
                assert_eq!(
                    (stage(volume), warm.rows()),
                    (Some(Stage::Mark), 0),
                    "the attempt ended at the marks and installed no slot"
                );
                assert_eq!(progress(volume), cursors, "no install or index publication");
                assert!(volume.warm_decided(), "the collision decides the account");
            },
        );
    }
}

/// The loads of `a_fingerprint_collision_ends_collided_before_any_table_write` with each key's own fingerprint:
/// both entries in one chunk of the first destination, in two chunks of it, and in one chunk of the last. Each
/// ends `Open` and `Loaded` with both entries resident and the writer's units, so the shared fingerprint alone
/// ends those loads `Collided`.
#[test]
fn the_same_loads_with_each_key_s_own_fingerprint_end_open_and_loaded() {
    let (store, entries, writer) = written(2);
    for (split, at) in [(false, 0), (true, 0), (false, DESTINATIONS - 1)] {
        relaunch(
            &store,
            |storage, _| {
                let held = printed(storage, &entries);
                assert_ne!(held[0].1, held[1].1, "the two fingerprints differ");
                let mut shards: Vec<Vec<Chunk>> = vec![Vec::new(); DESTINATIONS];
                shards[at] = if split {
                    (held.iter())
                        .map(|pair| Chunk::holding(std::slice::from_ref(pair)))
                        .collect()
                } else {
                    vec![Chunk::holding(&held)]
                };
                SlotLoad::handed(shards)
            },
            |storage, volume, control| {
                settle(volume, control);
                assert_eq!(
                    (volume.metadata_outcome(), volume.readiness()),
                    (MetadataOutcome::Open, State::Loaded),
                    "split {split}, destination {at}"
                );
                assert_eq!(
                    (units(storage), resident(storage)),
                    (writer, 2),
                    "split {split}, destination {at}: both entries are resident"
                );
            },
        );
    }
}

/// The conversion counts a covered entry before the marks' collision check, so the recovery report keeps one
/// omission for a load that ends `Collided` and installs no entry.
#[test]
fn a_load_refused_at_the_marks_keeps_its_omitted_count() {
    let (store, entries, _) = written(3);
    relaunch_covered(
        &store,
        &[key(2)],
        |storage, _| {
            let mut load = handed(storage, entries.clone());
            let collided = collided(&mut load);
            load.shards[0] = vec![collided];
            load
        },
        |storage, volume, control| {
            let before = pristine(storage);
            reach(volume, control, Stage::Mark);
            let warm = volume.metadata.warm.as_ref().expect("staged");
            assert_eq!(warm.omitted, 1, "the conversion omitted the covered entry");
            settle(volume, control);
            refused(
                storage,
                volume,
                control,
                (MetadataOutcome::Collided, before),
            );
            assert!(volume.warm_decided(), "the collision decides the account");
            let retention = crate::failover::report::Retention::of(&volume.recovery_report());
            assert_eq!((retention.installed, retention.omitted), (Some(0), Some(1)));
        },
    );
}

/// Two keys of one fingerprint in a publication group above the first, the highest group of 64 spread fingerprints,
/// refuse the conversion `Collided`, so the collision check covers every group and not only the first.
#[test]
fn a_fingerprint_collision_in_a_later_publication_group_ends_collided() {
    let (store, entries, _) = written_in(many, 1);
    relaunch_in(many, &store, &[], whole(&entries), |storage, volume, _| {
        let index = storage.index().unwrap();
        let offsets = super::groups_of(&index.geometry).0;
        let group = |print: u64| {
            let route = index.hasher.reroute_unpaid(print, &index.geometry);
            let route = route.unwrap();
            offsets[route.position()] + (route.bucket() >> super::RUN_BITS)
        };
        let prints: Vec<u64> = (0u64..64).map(|n| n.wrapping_mul(SPREAD) | 1).collect();
        let at = (0..prints.len()).max_by_key(|&n| group(prints[n])).unwrap();
        assert!(group(prints[at]) > 0);
        let mut held = planted(&entries[0], 64, false, prints.iter().copied());
        held[(at + 1) % prints.len()].1 = prints[at];
        let (converted, _, _, _) = measured(storage, volume, &held);
        assert_eq!(converted.refusal, Some(MetadataOutcome::Collided));
    });
}

/// An entry whose `(key, version)` the tenure's coverage covers and an entry whose deadline lies below the earliest
/// bound of the load's reading are omitted: their keys miss at `Live`, their units are free, so the allocator's free
/// units exceed the writer's by theirs, and the conversion counts them; the other entry serves.
#[test]
fn a_covered_or_expired_entry_is_omitted_and_its_units_stay_free() {
    let (store, mut entries, writer) = written(3);
    let expired = entries
        .iter_mut()
        .find(|entry| entry.key == key(3))
        .unwrap();
    expired.deadline_ns = u64::from(expired.lifetime_ms) * 1_000_000 + 1;
    relaunch_covered(
        &store,
        &[key(2)],
        whole(&entries),
        |storage, volume, control| {
            settle(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            let warm = volume.metadata.warm.as_ref().unwrap();
            assert_eq!((warm.rows(), warm.omitted, warm.expired), (1, 1, 1));
            let report = volume.recovery_record().warm;
            assert_eq!((report.omitted, report.expired), (1, 1));
            assert_eq!(
                (units(storage).0, first_publish(storage, volume)),
                (writer.0, 2),
                "the omitted entries keep their units until the first Publish returns them"
            );
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            for n in [2, 3] {
                assert!(
                    matches!(lookup(&mut reader, &key(n), 4), Err(LookupError::Missing)),
                    "key {n}"
                );
            }
            assert_eq!(
                served(storage, volume, control, 1),
                [&key(1)[..4], &[1; 40][..]].concat()
            );
        },
    );
}

/// Keys 1, 3, and 5 leave three one-unit runs. With `RETURNS` set to 1 and clock looks 20 µs apart, each hold that
/// starts with a run left returns one run, and a storage tick preserves the held runs. Each hold that returns a unit
/// signals room to a waiting PUT.
#[test]
fn units_a_load_left_out_return_hold_by_hold_behind_the_first_publish_and_each_hold_wakes_a_waiting_put()
 {
    use crate::storage::{FillHold, HeldCause};
    let (store, entries, _) = written(5);
    relaunch_covered(
        &store,
        &[key(1), key(3), key(5)],
        whole(&entries),
        |storage, volume, control| {
            settle(volume, control);
            replayed(storage, volume);
            storage.readiness.opened();
            super::RETURNS.set(1);
            let free = units(storage).0;
            let seen = |storage: &Storage<TestPlatform>, volume: &TestVolume<'_, '_>| {
                let left = volume.fills_held().map(|FillHold { cause, units }| {
                    assert_eq!(cause, HeldCause::LeftOut);
                    units
                });
                (left, units(storage).0 - free, storage.take_room())
            };
            tick(volume, control);
            let _ = storage.take_room();
            assert_eq!(
                seen(storage, volume),
                (Some(3), 0, false),
                "ahead of the first Publish no tick returns a unit"
            );
            storage.platform.ticks(&[Some(0), Some(20_000)]);
            volume.replaced();
            assert_eq!(seen(storage, volume), (Some(2), 1, true));
            tick(volume, control);
            assert_eq!(
                seen(storage, volume),
                (Some(2), 1, false),
                "a tick of the storage returns no run"
            );
            storage.platform.ticks(&[Some(0), Some(20_000)]);
            volume.return_left();
            assert_eq!(seen(storage, volume), (Some(1), 2, true));
            volume.return_left();
            assert_eq!(seen(storage, volume), (None, 3, true));
            volume.return_left();
            assert_eq!(
                seen(storage, volume),
                (None, 3, false),
                "a hold with no run left returns nothing and wakes no PUT"
            );
        },
    );
}

#[test]
fn a_kept_place_stays_taken_and_apart_from_the_units_a_load_left_out_which_the_first_publish_returns()
 {
    use super::super::super::conservation::Holdings;
    use super::super::super::device::DeviceStatus;
    use super::super::super::device::sim::Fault;
    use super::super::super::owner_fixture::{fill_holds, held_units, units_free};
    use super::super::super::publish_tests::budget;
    use super::super::super::writable_tests::reserve;
    use crate::storage::FillReserveError;
    let (store, entries, _) = written(5);
    relaunch_covered(
        &store,
        &[key(1), key(3), key(5)],
        whole(&entries),
        |storage, volume, control| {
            let judged = |case: &str| {
                let (mut holdings, mut bindings) = (Holdings::default(), Vec::new());
                storage.bindings_into(&mut bindings).unwrap();
                storage.holdings_into(&mut holdings);
                assert_eq!(holdings.judge(&bindings), Ok(()), "{case}");
            };
            let left = |volume: &TestVolume<'_, '_>| volume.fills_held().map(|held| held.units);
            settle(volume, control);
            replayed(storage, volume);
            storage.readiness.opened();
            assert_eq!((left(volume), storage.kept_units()), (Some(3), 0));
            let free = units(storage).0;
            fill_holds(storage, crate::storage::extent::HOLD_LIMIT);
            let mut fill = reserve(storage, &key(9), 0, 40).expect("premise: the reservation");
            let place = held_units(storage, fill.id());
            let body = super::super::super::writable_tests::bytes(40, 9);
            fill.receive(
                volume,
                &body,
                &mut super::super::super::volume_fixture::ample_io(),
            )
            .expect("premise: the volume takes the bytes");
            let (write, _) =
                *(submitted(control, Operation::Write).last()).expect("premise: its write");
            control.fault(write, Fault::Status(DeviceStatus::Kernel(-5)));
            for _ in 0..8 {
                tick(volume, control);
            }
            assert!(fill.progress(volume).failed, "premise: the write failed");
            fill.abort();
            let _ = storage.service(&mut budget()).unwrap();
            fill_holds(storage, 0);
            assert_eq!(storage.kept_units(), u64::from(place.1));
            assert_eq!((left(volume), units(storage).0), (Some(3), free - 1));
            judged("one kept unit beside three left out");
            volume.replaced();
            for _ in 0..8 {
                tick(volume, control);
            }
            assert_eq!((left(volume), units(storage).0), (None, free - 1 + 3));
            assert_eq!(storage.kept_units(), u64::from(place.1));
            assert!(!units_free(storage, place), "the kept place stays taken");
            judged("the kept unit alone");
            assert_eq!(
                reserve(storage, &key(10), 0, 40).err(),
                Some(FillReserveError::WritesFailed)
            );
        },
    );
}

fn held_left(storage: &Storage<TestPlatform>, (free, looks): (u64, usize)) -> (usize, u64, usize) {
    let runs = (storage.left.lock().unwrap().runs.iter())
        .map(Vec::len)
        .sum();
    let looked = storage.platform.samples_taken() - looks;
    (runs, units(storage).0 - free, looked)
}

/// Of 200 one-unit runs, the first hold returns 128: its third clock look is 20,000 ns after its first. A hold
/// whose clock yields `None` returns one batch of 64 runs. The last hold returns the remaining 8 runs.
#[test]
fn a_hold_returns_64_left_runs_between_two_looks_at_the_clock_and_ends_20_us_behind_its_first_look()
{
    let storage = many();
    let buffers = arena_with(4, receive_buffers(&storage));
    let (mut volume, _control) = attach_over(&storage, &buffers, &media(MEDIA)).unwrap();
    let free = units(&storage).0;
    volume.lay_left(200, 200);
    let free = free - 200;
    assert_eq!(units(&storage).0, free, "premise: the list holds its units");
    storage
        .platform
        .ticks(&[Some(1_000), Some(20_999), Some(21_000)]);
    let looks = storage.platform.samples_taken();
    volume.return_left();
    assert_eq!(
        held_left(&storage, (free, looks)),
        (72, 128, 3),
        "the hold ends at its first look 20,000 ns behind the one it began with"
    );
    assert!(volume.returning);
    storage.platform.ticks(&[None]);
    let looks = storage.platform.samples_taken();
    volume.return_left();
    assert_eq!(
        held_left(&storage, (free, looks)),
        (8, 192, 1),
        "a hold whose clock gives no sample returns one batch"
    );
    assert!(volume.returning);
    let looks = storage.platform.samples_taken();
    volume.return_left();
    assert_eq!(
        held_left(&storage, (free, looks)),
        (0, 200, 0),
        "a list of fewer runs than a batch returns without a look at the clock"
    );
    assert!(!volume.returning);
    assert_eq!(volume.fills_held(), None);
}

#[test]
fn a_left_list_starts_a_new_piece_behind_4096_runs_and_joins_a_neighbour_into_the_last_run() {
    let locator = |start: u64| super::ExtentLocator::new(start, 1).unwrap().bits();
    let apart = (0..4097).map(|n| locator(2 * n));
    let extents: Vec<u64> = apart.chain([locator(2 * 4096 + 1)]).collect();
    let mut held = vec![0; 129];
    let (pieces, units) = super::hold_left(&mut held, extents.iter());
    let lens: Vec<usize> = pieces.iter().map(Vec::len).collect();
    assert_eq!(
        (units, lens),
        (4098, vec![4096, 1]),
        "4,097 runs apart and one unit that joins the last"
    );
    assert_eq!(
        (pieces[0][4095], pieces[1][0]),
        ((8190, 8191), (8192, 8194)),
        "the first piece ends at its 4,096th run and the neighbour lengthens the run behind it"
    );
}

#[test]
fn a_hold_that_empties_a_piece_of_the_left_list_leaves_the_list_the_bytes_of_its_other_pieces() {
    let storage = many();
    let buffers = arena_with(4, receive_buffers(&storage));
    let (mut volume, _control) = attach_over(&storage, &buffers, &media(MEDIA)).unwrap();
    volume.lay_left(200, 50);
    super::RETURNS.set(50);
    storage.platform.ticks(&[None]);
    for pieces in (0..4).rev() {
        volume.return_left();
        let left = storage.left.lock().unwrap();
        let held: usize = left.runs.iter().map(Vec::capacity).sum();
        let bytes = held * size_of::<(u64, u64)>();
        assert_eq!(
            (left.units, bytes),
            (pieces * 50, pieces as usize * 50 * 16),
            "behind the hold the list holds {pieces} pieces of 50 runs, 16 bytes a run"
        );
    }
}

/// A chunk that dropped its first entry, as a seal drops a superseded one, names each entry it holds by the entry's
/// place in the run: the places skip the dropped one and each reads its own entry back. The load installs the held
/// entries from those places, so the dropped key misses at `Live` and each held key serves its own bytes.
#[test]
fn a_chunk_that_dropped_an_entry_installs_the_held_entries_from_their_own_places() {
    let (store, entries, writer) = written(3);
    relaunch(
        &store,
        |storage, _| {
            let chunk = Chunk::holding(&printed(storage, &entries)).without(&[0]);
            assert_eq!(chunk.len(), 2);
            let places: Vec<usize> = chunk.placed().map(|(at, _, _)| at).collect();
            assert_eq!(places, [1, 2]);
            for (at, entry, _) in chunk.placed() {
                assert_eq!(chunk.at(at), entry);
                assert_eq!(entry.identity.key, entries[at].key);
            }
            SlotLoad::handed(vec![vec![chunk]])
        },
        |storage, volume, control| {
            settle(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(
                units(storage).0,
                writer.0 + 1,
                "the dropped entry's unit is free"
            );
            live(storage, volume);
            let dropped = entries[0].key;
            let mut reader = storage.register().unwrap();
            assert!(matches!(
                lookup(&mut reader, &dropped, 4),
                Err(LookupError::Missing)
            ));
            drop(reader);
            for entry in &entries[1..] {
                let n = entry.key[0];
                assert_eq!(
                    served(storage, volume, control, n),
                    [&key(n)[..4], &[n; 40][..]].concat()
                );
            }
        },
    );
}

/// Entries that name each other's extents restore, but each read finds the other record's header at residency and
/// refuses it, so no byte of the wrong object is exposed.
#[test]
fn a_reused_payload_unit_fails_identity_at_residency() {
    let (store, mut entries, _) = written(2);
    let (first, second) = (entries[0].extents.clone(), entries[1].extents.clone());
    (entries[0].extents, entries[1].extents) = (second, first);
    relaunch(&store, whole(&entries), |storage, volume, control| {
        settle(volume, control);
        live(storage, volume);
        let mut reader = storage.register().unwrap();
        for n in [1, 2] {
            let lease = lookup(&mut reader, &key(n), 4).expect("the index maps the restored key");
            let delivered = read_back(volume, control, &lease);
            assert!(
                matches!(delivered.status, ReadStatus::HeaderMismatch(_)),
                "key {n}: {:?}",
                delivered.status
            );
            assert!(delivered.bytes.is_empty(), "key {n}");
        }
        let reads = volume.report();
        let counted = (
            reads.header_mismatch,
            reads.complete,
            reads.complete_earlier,
        );
        assert_eq!(counted, (2, 0, 0));
    });
}

/// A planted edit of a decoded load.
pub(super) type Edit = fn(&mut SlotLoad);

/// A slot torn in its last data unit loads the entries of its intact units only with its loss record: the damage
/// names the failed unit and raises the stale-write alarm, the survivors serve, the lost entries miss and their units
/// are free. A load whose verdict refuses installs nothing, an unread unit or suffix block refuses
/// `Unreadable`, damaged suffix history refuses `StaleWrite`, and so does damage that leaves no entry of the slot,
/// each with no table write.
#[test]
fn a_damaged_load_installs_its_survivors_only_with_its_loss_record() {
    let (store, entries, writer) = written_in(wide, 44);
    let lost: Vec<[u8; 32]> = entries[41..].iter().map(|entry| entry.key).collect();
    relaunch_in(
        wide,
        &store,
        &[],
        |storage, reader| decoded(storage, &entries, reader, true),
        |storage, volume, control| {
            settle(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            let warm = volume.metadata.warm.as_ref().unwrap();
            let report = volume.recovery_report().warm;
            assert_eq!(
                (
                    report.failed_units,
                    report.unread_units,
                    report.first_damage.map(|first| matches!(
                        first,
                        super::super::super::recovery::checkpoint::UnitDamage::Chunk { unit: 2 }
                    )),
                    report.omitted,
                    report.installed
                ),
                (1, 0, Some(true), 0, 41),
                "the loss record names the torn unit and the installed count"
            );
            // The committed load decides the report entry's retention account, which names the same loss.
            assert!(volume.warm_decided(), "the commit decides the account");
            let full = volume.recovery_report();
            let retention = crate::failover::report::Retention::of(&full);
            assert_eq!(
                (
                    retention.failed_units,
                    retention.unread_units,
                    retention.first_damage,
                    retention.installed,
                    retention.omitted,
                    retention.held_units,
                ),
                (
                    1,
                    0,
                    Some(crate::failover::report::Damage::Chunk),
                    Some(41),
                    Some(0),
                    full.held_units,
                ),
                "{retention:?}"
            );
            assert_eq!(warm.rows(), 41);
            assert_eq!(
                units(storage).0,
                writer.0 + lost.len() as u64,
                "the lost entries' units are free"
            );
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            for key in &lost {
                assert!(matches!(
                    lookup(&mut reader, key, 4),
                    Err(LookupError::Missing)
                ));
            }
            let survivor = entries[0].key;
            let lease = lookup(&mut reader, &survivor, 4).expect("a survivor serves");
            assert_eq!(
                read_back(volume, control, &lease).status,
                ReadStatus::Complete
            );
        },
    );
    let refusals: [(Edit, LoadRefusal); 4] = [
        (
            |load| load.verdict = Err(LoadRefusal::StaleWrite),
            LoadRefusal::StaleWrite,
        ),
        (|load| load.suffix.unread.push(5), LoadRefusal::Unreadable),
        (
            |load| {
                load.suffix
                    .damage
                    .push(super::super::super::recovery::delta_replay::Hole {
                        lsn: 5,
                        cause: super::super::super::recovery::delta::BlockHole::Chunk,
                    })
            },
            LoadRefusal::StaleWrite,
        ),
        (
            |load| {
                load.suffix.withheld += 1;
            },
            LoadRefusal::Unrestorable,
        ),
    ];
    for (edit, refusal) in refusals {
        relaunch_in(
            wide,
            &store,
            &[],
            |storage, reader| {
                let mut load = decoded(storage, &entries, reader, true);
                edit(&mut load);
                load
            },
            |storage, volume, control| {
                let before = pristine(storage);
                settle(volume, control);
                let outcome = volume.metadata_outcome();
                assert_eq!(
                    crate::failover::report::Metadata::from(&outcome),
                    crate::failover::report::Metadata::Unloadable,
                    "{refusal:?}"
                );
                assert!(
                    volume.warm_decided(),
                    "{refusal:?}: a refused load keeps its recorded account"
                );
                refused(
                    storage,
                    volume,
                    control,
                    (MetadataOutcome::Unloadable(refusal), before),
                );
            },
        );
    }
    relaunch_in(
        wide,
        &store,
        &[],
        |storage, reader| {
            let (layout, ck, bytes) = super::super::super::checkpoint::tests::slot_image_under(
                &entries,
                false,
                entries[0].session,
            );
            let index = storage.index().unwrap();
            let mut slot = SlotReader::new(
                Crc32c::detect(),
                &layout,
                shard(),
                (ck, 0, &[]),
                reader,
                (limits(storage), &EngineBudget::unlimited()),
                (index.hasher.clone(), DESTINATIONS),
            )
            .unwrap();
            let _ = bytes;
            while !slot.done() {
                let range = slot.next_read().unwrap();
                slot.fail_read(range);
            }
            slot.load()
        },
        |storage, volume, control| {
            let before = pristine(storage);
            settle(volume, control);
            refused(
                storage,
                volume,
                control,
                (MetadataOutcome::Unloadable(LoadRefusal::Unreadable), before),
            );
        },
    );
    // Every unit of the slot fails its check, so the damage leaves no entry of the slot: committing would replace the
    // retained set with the suffix's entries alone, and the attempt refuses `StaleWrite` with the loss recorded and no
    // table write.
    relaunch_in(
        wide,
        &store,
        &[],
        |storage, reader| {
            let (layout, ck, bytes) = super::super::super::checkpoint::tests::slot_image_under(
                &entries,
                false,
                entries[0].session,
            );
            let index = storage.index().unwrap();
            let mut slot = SlotReader::new(
                Crc32c::detect(),
                &layout,
                shard(),
                (ck, 0, &[]),
                reader,
                (limits(storage), &EngineBudget::unlimited()),
                (index.hasher.clone(), DESTINATIONS),
            )
            .unwrap();
            while !slot.done() {
                let range = slot.next_read().unwrap();
                let start = range.start() as usize;
                let mut torn = bytes[start..start + range.byte_len() as usize].to_vec();
                torn.iter_mut().for_each(|byte| *byte ^= 0x5a);
                slot.complete(range, &torn);
            }
            let mut load = slot.load();
            assert_eq!(load.slot_found, 0, "every unit of the slot failed");
            // A live suffix entry beside the lost slot leaves the load nonempty, and the attempt still refuses.
            let index = storage.index().unwrap();
            let mut words = [0; crate::index::LANES];
            (index.hasher).fingerprints(std::slice::from_ref(&entries[0].key), &mut words);
            load.shards[0].push(Chunk::holding(&[(entries[0].clone(), words[0])]));
            load
        },
        |storage, volume, control| {
            let before = pristine(storage);
            settle(volume, control);
            assert!(
                volume.recovery_report().warm.failed_units > 0,
                "the loss is recorded"
            );
            refused(
                storage,
                volume,
                control,
                (MetadataOutcome::Unloadable(LoadRefusal::StaleWrite), before),
            );
        },
    );
    // An empty checkpoint is unit 0 alone, which holds only counts: its damage loses no entry, so the load opens with
    // the suffix's entry and the damage in the report.
    relaunch_in(
        wide,
        &store,
        &[],
        |storage, reader| {
            let (layout, ck, bytes) = super::super::super::checkpoint::tests::slot_image_under(
                &[],
                false,
                entries[0].session,
            );
            assert_eq!(ck.units, 1, "an empty checkpoint is one unit");
            let index = storage.index().unwrap();
            let mut slot = SlotReader::new(
                Crc32c::detect(),
                &layout,
                shard(),
                (ck, 0, &[]),
                reader,
                (limits(storage), &EngineBudget::unlimited()),
                (index.hasher.clone(), DESTINATIONS),
            )
            .unwrap();
            while !slot.done() {
                let range = slot.next_read().unwrap();
                let start = range.start() as usize;
                let mut torn = bytes[start..start + range.byte_len() as usize].to_vec();
                torn.iter_mut().for_each(|byte| *byte ^= 0x5a);
                slot.complete(range, &torn);
            }
            let mut load = slot.load();
            assert!(load.damage.is_some(), "unit 0 failed");
            let mut words = [0; crate::index::LANES];
            (index.hasher).fingerprints(std::slice::from_ref(&entries[0].key), &mut words);
            load.shards[0].push(Chunk::holding(&[(entries[0].clone(), words[0])]));
            load
        },
        |storage, volume, control| {
            settle(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(volume.recovery_report().warm.failed_units, 1);
            assert_eq!(resident(storage), 1, "the suffix's entry installs");
        },
    );
}

#[test]
fn a_block_of_the_other_encoding_refuses_behind_the_guard_s_refusal_and_an_unread_block() {
    let (store, entries, _) = written_in(wide, 44);
    let rows: [(&str, Edit, LoadRefusal); 6] = [
        (
            "a block of the other encoding alone",
            |_| {},
            LoadRefusal::OtherEncoding,
        ),
        (
            "the guard refuses Entries beside the block",
            |load| load.verdict = Err(LoadRefusal::Entries),
            LoadRefusal::Entries,
        ),
        (
            "the guard refuses StaleWrite beside the block",
            |load| load.verdict = Err(LoadRefusal::StaleWrite),
            LoadRefusal::StaleWrite,
        ),
        (
            "a suffix block went unread beside the block",
            |load| load.suffix.unread.push(6),
            LoadRefusal::Unreadable,
        ),
        (
            "the guard refuses Entries beside the block and an unread suffix block",
            |load| {
                load.verdict = Err(LoadRefusal::Entries);
                load.suffix.unread.push(6);
            },
            LoadRefusal::Entries,
        ),
        (
            "the guard refuses Entries beside the block and an unread unit of the slot",
            |load| {
                load.verdict = Err(LoadRefusal::Entries);
                load.damage = Some(super::super::super::recovery::checkpoint::Damage {
                    first: super::super::super::recovery::checkpoint::UnitDamage::Unread {
                        unit: 1,
                    },
                    failed: Vec::new(),
                    unread: vec![1],
                    other: false,
                });
            },
            LoadRefusal::Entries,
        ),
    ];
    for (row, beside, refusal) in rows {
        relaunch_in(
            wide,
            &store,
            &[],
            |storage, reader| {
                let mut load = decoded(storage, &entries, reader, false);
                load.suffix.other.push(5);
                beside(&mut load);
                load
            },
            |storage, volume, control| {
                let before = pristine(storage);
                settle(volume, control);
                assert_eq!(
                    volume.metadata_outcome(),
                    MetadataOutcome::Unloadable(refusal),
                    "{row}"
                );
                refused(
                    storage,
                    volume,
                    control,
                    (MetadataOutcome::Unloadable(refusal), before),
                );
            },
        );
    }
}

/// The warm bootstrap reads and writes no device unit, so a foreign tenure's activation record at the activation unit
/// neither reaches the load nor changes: the slot's entries serve and the unit keeps the foreign bytes.
#[test]
fn a_foreign_activation_record_changes_no_warm_load() {
    use super::super::super::recovery::session_at;
    use super::super::activation::{Activation, RECORD_LEN, UNIT};
    let (store, entries, _) = written(2);
    let at = UNIT as usize * crate::storage::IO_UNIT;
    let mut record = [0; RECORD_LEN];
    Activation::of(
        crate::failover::records::VolumeId::new("vol-0fedcba9876543210").unwrap(),
        &session_at(7, 2),
    )
    .encode(Crc32c::detect(), &mut record);
    store.borrow_mut()[at..at + RECORD_LEN].copy_from_slice(&record);
    relaunch(&store, whole(&entries), |storage, volume, control| {
        settle(volume, control);
        assert_eq!(
            past_the_root_gate(volume, control),
            0,
            "no device command past the root gate"
        );
        live(storage, volume);
        assert_eq!(
            served(storage, volume, control, 1),
            [&key(1)[..4], &[1; 40][..]].concat()
        );
    });
    assert_eq!(store.borrow()[at..at + RECORD_LEN], record[..]);
}

/// An install worker that panics, here at a free slot whose word carries a flag, leaves the pool gate poisoned, so
/// tables the other lanes wrote and no fold completed admit no holder, and ends the attempt `MetadataFailed` with no
/// device command and no commit: a reservation refuses `Closed`, as the ended attempt closed admission, the media stay
/// as the writer left them, and a relaunch loads the same entries warm.
#[test]
fn a_panicking_install_worker_poisons_the_gate_and_fails_the_attempt_closed() {
    let (store, entries, writer) = written(3);
    let image = store.borrow().clone();
    relaunch(&store, whole(&entries), |storage, volume, control| {
        reach(volume, control, Stage::Install);
        // `Lane::install` panics at a free slot whose word carries a flag, before it writes the slot.
        let slot = entries[1].slot();
        storage.live_pool().unwrap().records()[slot]
            .ident
            .store(u64::MAX, std::sync::atomic::Ordering::Relaxed);
        tick(volume, control);
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::MetadataFailed);
        assert_ne!(volume.readiness(), State::Loaded);
        let live = storage.live_pool().unwrap();
        assert!(
            matches!(
                live.try_lock_quiet(),
                Err(super::super::super::gate::GateError::Poisoned)
            ),
            "the gate stays poisoned"
        );
        let mut budget = super::super::super::budget::WorkBudget::new(1 << 20);
        // The ended attempt closed admission, so the reservation refuses before it reaches the poisoned gate.
        assert!(matches!(
            storage.reserve(Some(0), Some(100), &mut budget),
            Err(ReserveError::Closed)
        ));
        assert_eq!(
            past_the_root_gate(volume, control),
            0,
            "no device command past the root gate"
        );
    });
    assert!(*store.borrow() == image);
    relaunch(&store, whole(&entries), |storage, volume, control| {
        settle(volume, control);
        assert_eq!(units(storage), writer);
        live(storage, volume);
        assert_eq!(
            served(storage, volume, control, 3),
            [&key(3)[..4], &[3; 40][..]].concat()
        );
    });
}

/// Mark bands of one word each: an extent crossing from the first band into the second spills its bits past the first
/// band's words, and the holder finds a unit the second band marked, or marks the spilled units once when no other
/// extent holds them; disjoint extents on either side of the edge mark without an overlap.
#[test]
fn an_overlap_across_a_mark_band_edge_is_found_by_the_holder() {
    let pack = |start: u64, units: u32| super::ExtentLocator::new(start, units).unwrap().bits();
    let cases = [
        (vec![pack(63, 2)], vec![pack(64, 1)], true, [1 << 63, 1]),
        (vec![pack(63, 2)], vec![pack(65, 1)], false, [1 << 63, 0b11]),
        (
            vec![pack(10, 2)],
            vec![pack(64, 3)],
            false,
            [0b11 << 10, 0b111],
        ),
    ];
    for (first, second, overlap, words) in cases {
        let mut held = vec![0; 2];
        let bands = [first, second];
        let (low, high) = held.split_at_mut(1);
        let marks = [
            super::mark(low, 0, bands[0].iter()),
            super::mark(high, 1, bands[1].iter()),
        ];
        assert_eq!(super::overlapped(&mut held, marks), overlap, "{bands:?}");
        if !overlap {
            assert_eq!(held, words, "{bands:?}");
        }
    }
}

/// The same band edge on a volume: on the wide storage's two mark bands, one bitmap word each, a two-unit extent from
/// unit 63 and a one-unit extent at unit 64 refuse the attempt `Overlap` before any table write.
#[test]
fn an_overlap_across_a_mark_band_edge_refuses_before_any_table_write() {
    let (store, entries, _) = written_in(wide, 2);
    let mut crossing = entries[0].clone();
    crossing.extents = vec![super::ExtentLocator::new(63, 2).unwrap().bits()];
    let mut inside = named(&entries[1], 9, 40);
    inside.extents = vec![super::ExtentLocator::new(64, 1).unwrap().bits()];
    relaunch_in(
        wide,
        &store,
        &[],
        |storage, _| handed(storage, vec![crossing, inside]),
        |storage, volume, control| {
            let before = pristine(storage);
            settle(volume, control);
            assert_eq!(volume.metadata.warm.as_ref().unwrap().split.band, 1);
            refused(
                storage,
                volume,
                control,
                (MetadataOutcome::Unloadable(LoadRefusal::Overlap), before),
            );
        },
    );
}

/// A storage of 512 slots over four index shards whose warm bootstrap runs four lanes of 128 slots each.
fn many() -> Storage<TestPlatform> {
    many_with(|_| {})
}

pub(super) fn many_with(
    edit: impl FnOnce(&mut super::super::VolumeConfig),
) -> Storage<TestPlatform> {
    let fills = [2, 2, 2, 2];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&[190, 190, 190, 190], (1, 1), 1)
    };
    let mut volume = super::super::test_volume_with(513 * super::super::super::IO_UNIT, 256, 512);
    volume.recovery.helpers = 4;
    volume.recovery.jobs = 8;
    edit(&mut volume);
    let config = StorageConfig {
        lease_limit: 16,
        volume,
        ..storage_config(512)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
}

const ROOMY_PAIRS: [(u64, u64); 2] = [(0x5eed_0002, 0x5eed_1002), (0x5eed_0004, 0x5eed_1004)];

/// The 240-slot pool gives each tested shard more room than its even share of the slots.
fn roomy<const SHARDS: usize, const PAIR: usize>() -> Storage<TestPlatform> {
    let room = match SHARDS {
        2 => 169,
        4 => 105,
        _ => 46,
    };
    let (limits, fills) = ([room; SHARDS], [1; SHARDS]);
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let config = StorageConfig {
        lease_limit: 16,
        volume: super::super::test_volume_with(241 * super::super::super::IO_UNIT, 256, 240),
        ..storage_config(240)
    };
    let mut storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    let (k0, k1) = ROOMY_PAIRS[PAIR];
    storage.install_hasher(crate::index::KeyHasher::with_key_pair(k0, k1));
    storage.platform.ticks(&[Some(1)]);
    storage
}

fn fullest(storage: &Storage<TestPlatform>, count: u8) -> usize {
    let shards = storage.index().unwrap().geometry.shards().len();
    let mut placed = vec![0usize; shards];
    for n in 1..=count {
        placed[storage.route(&key(n)).unwrap().shard().0] += 1;
    }
    placed.into_iter().max().unwrap()
}

/// For both 233 and 240 keys, writing and warm loading each require more than `240 / SHARDS` slots in the fullest
/// shard.
#[test]
fn a_nearly_full_pool_fills_and_opens_warm_over_2_4_and_16_shards() {
    fn case<const SHARDS: usize>() {
        for count in [233u8, 240] {
            let keyed: Vec<(u8, usize)> = (1..=count).map(|n| (n, 40)).collect();
            let share = 240 / SHARDS;
            let written = fullest(&roomy::<SHARDS, 0>(), count);
            assert!(written > share, "{SHARDS} shards, {count} keys: {written}");
            let (store, entries, writer) = written_keyed(roomy::<SHARDS, 0>, &keyed);
            relaunch_in(
                roomy::<SHARDS, 1>,
                &store,
                &[],
                |storage, _| handed_by_shard(storage, &entries),
                |storage, volume, control| {
                    let loaded = fullest(storage, count);
                    assert!(loaded > share, "{SHARDS} shards, {count} keys: {loaded}");
                    for _ in 0..256 {
                        if !volume.readiness().initializing() {
                            break;
                        }
                        tick(volume, control);
                    }
                    assert_eq!(
                        volume.metadata_outcome(),
                        MetadataOutcome::Open,
                        "{SHARDS} shards, {count} keys"
                    );
                    assert_eq!((units(storage), resident(storage)), (writer, entries.len()));
                    live(storage, volume);
                    let mut reader = storage.register().unwrap();
                    for entry in &entries {
                        drop(lookup(&mut reader, &entry.key, 4).expect("every restored key maps"));
                    }
                },
            );
        }
    }
    case::<2>();
    case::<4>();
    case::<16>();
}

/// Over four lanes of 128 slots and runs of 16 entries a lane a tick, a load of 200 entries spread over the lanes and
/// the four index shards installs in several ticks with more than one lane holding entries, publishes nothing until
/// every install tick ran, then publishes in several ticks, and serves every key at `Live` with the writer's free and
/// placeable units and one resident slot per entry.
#[test]
fn a_load_over_four_lanes_and_many_ticks_serves_every_key_at_live() {
    let (store, entries, writer) = written_in(many, 200);
    relaunch_in(
        many,
        &store,
        &[],
        whole(&entries),
        |storage, volume, control| {
            let lanes = |volume: &TestVolume<'_, '_>| {
                let warm = volume.metadata.warm.as_ref().unwrap();
                let lane = warm.split.lane;
                let used: std::collections::BTreeSet<usize> =
                    entries.iter().map(|entry| entry.slot() / lane).collect();
                (warm.split.lanes, used.len())
            };
            let (mut installs, mut publishes, mut rounds) = (0, 0, 0);
            let published = |volume: &TestVolume<'_, '_>| {
                (volume.metadata.warm.as_ref())
                    .map_or(0, |warm| warm.published.iter().sum::<usize>())
            };
            let mut reader = storage.register().unwrap();
            while volume.readiness().initializing() {
                let at = stage(volume);
                installs += usize::from(at == Some(Stage::Install));
                publishes += usize::from(at == Some(Stage::Publish));
                if at == Some(Stage::Publish) {
                    assert_eq!(
                        resident(storage),
                        entries.len(),
                        "publication follows every install"
                    );
                }
                tick(volume, control);
                if at == Some(Stage::Install) {
                    assert_eq!(published(volume), 0, "no pair publishes beside an install");
                    assert!(
                        (entries.iter()).all(|entry| matches!(
                            lookup(&mut reader, &entry.key, 4),
                            Err(LookupError::Missing)
                        )),
                        "no restored key maps in the index after an install tick"
                    );
                }
                rounds += 1;
                assert!(rounds < 256, "the load ends");
            }
            let (count, used) = lanes(volume);
            assert_eq!(count, 4);
            assert!(used > 1, "entries reach {used} lanes");
            assert!(
                installs > 1 && publishes > 1,
                "{installs} install and {publishes} publication ticks"
            );
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!((units(storage), resident(storage)), (writer, entries.len()));
            live(storage, volume);
            for n in (1..).take(entries.len()) {
                assert_eq!(
                    served(storage, volume, control, n),
                    [&key(n)[..4], &[n; 40][..]].concat(),
                    "key {n}"
                );
            }
        },
    );
}

/// Per lane, each mark tick checks at most `INSTALL_RUN` destination entries for collisions and places at most
/// `INSTALL_RUN` pairs. The stage takes the tick count of its busiest lane, and the load
/// then opens with one resident slot per entry.
#[test]
fn each_mark_tick_takes_one_install_run_per_lane() {
    use super::INSTALL_RUN;
    let (store, entries, writer) = written_in(many, 200);
    relaunch_in(
        many,
        &store,
        &[],
        whole(&entries),
        |storage, volume, control| {
            reach(volume, control, Stage::Mark);
            let warm = volume.metadata.warm.as_ref().unwrap();
            let (lanes, band) = (warm.split.lanes, warm.split.band);
            assert!(
                lanes == 4 && warm.destinations <= lanes,
                "a lane per destination"
            );
            let routed: Vec<usize> = (0..lanes)
                .map(|destination| {
                    let pieces = warm.converted.iter();
                    let pieces = pieces.filter(|piece| piece.destination == destination);
                    pieces
                        .map(|piece| piece.placed.len() + piece.late.len())
                        .sum()
                })
                .collect();
            let extents: Vec<usize> = (0..lanes)
                .map(|lane| {
                    (warm.converted.iter())
                        .map(|piece| piece.extents[lane].len())
                        .sum()
                })
                .collect();
            let all = (routed.iter().sum(), extents.iter().sum(), warm.units);
            assert_eq!(all, (200, 200, 200), "every entry holds one unit");
            let run = |left: usize| left.min(INSTALL_RUN);
            let runs = |work: usize| work.div_ceil(INSTALL_RUN);
            let needs = |lane: usize| {
                let passes = 3 * runs(routed[lane]).max(1) - 2;
                passes.max(runs(extents[lane]))
            };
            let expected = (0..lanes).map(needs).max().unwrap();
            assert!(expected > 1, "premise: the marks span ticks");
            let mut model = vec![([0; 3], 0); lanes];
            let mut before = vec![0; lanes];
            let mut ticks = 0;
            while stage(volume) == Some(Stage::Mark) {
                tick(volume, control);
                ticks += 1;
                let warm = volume.metadata.warm.as_ref().unwrap();
                for (lane, (passes, marked)) in model.iter_mut().enumerate() {
                    let entries = routed[lane];
                    for pass in 0..3 {
                        if pass == 0 || passes[pass - 1] == entries {
                            passes[pass] += run(entries - passes[pass]);
                        }
                    }
                    *marked += run(extents[lane] - *marked);
                    let found =
                        warm.marks
                            .get(lane)
                            .map_or(([entries; 3], extents[lane]), |marks| {
                                let pass = 3 * marks.grouped + marks.pass as usize;
                                let mut found = [0; 3];
                                found[..pass.min(3)].fill(entries);
                                if pass < 3 {
                                    found[pass] = marks.at;
                                }
                                (found, marks.marked)
                            });
                    assert_eq!(found, (*passes, *marked), "lane {lane}, tick {ticks}");
                    let placed = warm
                        .pairs
                        .get(lane)
                        .map_or(0, |pairs| pairs.iter().filter(|pair| pair.tag != 0).count());
                    let held = warm.held.chunks(band).nth(lane).unwrap_or(&[]);
                    let held: usize = held.iter().map(|word| word.count_ones() as usize).sum();
                    assert!(
                        placed - before[lane] <= INSTALL_RUN,
                        "lane {lane}, tick {ticks}"
                    );
                    assert_eq!(
                        held, *marked,
                        "lane {lane}, tick {ticks}: a unit per extent"
                    );
                    before[lane] = placed;
                }
            }
            assert_eq!(ticks, expected, "the ticks of the busiest lane");
            settle(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!((units(storage), resident(storage)), (writer, entries.len()));
        },
    );
}

/// A publication tick whose index shard gate another holder keeps retries within the tick and leaves the rest to a
/// later tick; once the gate is free the load completes and every key serves.
#[test]
fn a_held_shard_gate_defers_publication_to_a_later_tick() {
    let (store, entries, _) = written(3);
    relaunch(&store, whole(&entries), |storage, volume, control| {
        reach(volume, control, Stage::Publish);
        let gate = super::super::super::attempt_tests::gate(storage);
        let held = gate.try_lock().unwrap();
        tick(volume, control);
        assert_eq!(
            stage(volume),
            Some(Stage::Publish),
            "the held gate defers the run"
        );
        held.release();
        settle(volume, control);
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
        live(storage, volume);
        for n in 1..=3 {
            assert_eq!(
                served(storage, volume, control, n),
                [&key(n)[..4], &[n; 40][..]].concat()
            );
        }
    });
}

/// The insertion step of each of `slots`, read in one hold of the capture lock.
fn steps(storage: &Storage<TestPlatform>, slots: impl Iterator<Item = usize>) -> Vec<(usize, u64)> {
    let pool = storage.live_pool().unwrap();
    let capture = pool.capture_lock().unwrap();
    slots
        .map(|slot| (slot, pool.capture_step(&capture, slot)))
        .collect()
}

/// A load whose entries ascend by slot over three destinations installs each lane's slots in slot order, whatever
/// destination holds an entry and across the ticks a lane takes. The list behind each install tick but the last, which
/// links the whole list by slot, tells the order: from its tail on, each lane's members ascend by slot.
#[test]
fn an_ascending_load_installs_each_lane_in_slot_order_across_destinations_and_ticks() {
    let (store, entries, _) = written_in(many, 200);
    assert!(entries.is_sorted_by_key(CaptureEntry::slot));
    relaunch_in(
        many,
        &store,
        &[],
        |storage, _| handed(storage, entries.clone()),
        |storage, volume, control| {
            reach(volume, control, Stage::Install);
            let warm = volume.metadata.warm.as_ref().unwrap();
            let lane = warm.split.lane;
            let sources = (warm.converted.iter())
                .filter(|converted| !converted.placed.is_empty())
                .count();
            assert!(sources > 1, "{sources} destinations hold entries");
            assert!(
                warm.converted
                    .iter()
                    .all(|converted| converted.late.is_empty())
            );
            let (mut installs, mut most) = (0, 0);
            while stage(volume) == Some(Stage::Install) {
                let list = listed(storage);
                most = list.len();
                for at in 0..512_usize.div_ceil(lane) {
                    let members: Vec<_> = (list.iter()).filter(|&slot| slot / lane == at).collect();
                    assert!(
                        members.is_sorted(),
                        "lane {at} behind {installs} ticks: {members:?}"
                    );
                }
                tick(volume, control);
                installs += 1;
                assert!(installs < 64, "the installs end");
            }
            assert!(installs > 2, "{installs} install ticks");
            assert!(
                2 * most > entries.len(),
                "{most} of {} members stood ahead of the last tick",
                entries.len()
            );
            let installed = steps(storage, entries.iter().map(CaptureEntry::slot));
            assert!(installed.iter().all(|&(_, step)| step > 0));
        },
    );
}

/// A load whose entries descend by slot holds one ascending entry a conversion piece and every other entry late, and the
/// load opens with one resident slot an entry and serves every key's exact bytes at `Live`.
#[test]
fn a_load_in_descending_slot_order_installs_its_late_entries_and_serves_every_key() {
    let (store, entries, writer) = written_in(many, 200);
    let reversed: Vec<CaptureEntry> = entries.iter().rev().cloned().collect();
    relaunch_in(
        many,
        &store,
        &[],
        |storage, _| handed(storage, reversed),
        |storage, volume, control| {
            reach(volume, control, Stage::Install);
            let warm = volume.metadata.warm.as_ref().unwrap();
            let (ascending, late): (usize, usize) = (warm.converted.iter())
                .map(|converted| (converted.placed.len(), converted.late.len()))
                .fold((0, 0), |sum, held| (sum.0 + held.0, sum.1 + held.1));
            assert_eq!(ascending + late, entries.len());
            let pieces = warm.converted.len();
            assert!(
                ascending <= pieces,
                "{ascending} ascending entries over {pieces} pieces"
            );
            settle(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!((units(storage), resident(storage)), (writer, entries.len()));
            live(storage, volume);
            for n in (1..).take(entries.len()) {
                assert_eq!(
                    served(storage, volume, control, n),
                    [&key(n)[..4], &[n; 40][..]].concat(),
                    "key {n}"
                );
            }
        },
    );
}

/// A scoped worker the OS refuses to start ends the attempt `MetadataFailed` at the marks, the install and the
/// publication, with no device command: the install's refusal leaves the pool gate poisoned, since the workers that
/// ran left unfolded lanes, and a relaunch over the same media loads warm.
#[test]
fn a_refused_worker_start_fails_the_attempt_closed_at_every_parallel_stage() {
    let (store, entries, _) = written(3);
    for at in [Stage::Mark, Stage::Install, Stage::Publish] {
        relaunch(&store, whole(&entries), |storage, volume, control| {
            reach(volume, control, at);
            super::SPAWN_REFUSED.with(|refused| refused.set(true));
            tick(volume, control);
            super::SPAWN_REFUSED.with(|refused| refused.set(false));
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::MetadataFailed,
                "{at:?}"
            );
            assert_ne!(volume.readiness(), State::Loaded, "{at:?}");
            let gate = storage
                .live_pool()
                .unwrap()
                .try_lock_quiet()
                .map(|access| access.release());
            let expected = match at == Stage::Install {
                true => Err(super::super::super::gate::GateError::Poisoned),
                false => Ok(()),
            };
            assert_eq!(gate, expected, "{at:?}");
            assert_eq!(
                past_the_root_gate(volume, control),
                0,
                "{at:?}: no device command past the root gate"
            );
        });
    }
    relaunch(&store, whole(&entries), |storage, volume, control| {
        settle(volume, control);
        live(storage, volume);
        assert_eq!(
            served(storage, volume, control, 2),
            [&key(2)[..4], &[2; 40][..]].concat()
        );
    });
}

/// The `Bounds` rule runs before the omission rules: an extent past the payload refuses the attempt even on an entry
/// whose deadline passed, and so does a slot at the slot count, each with no table write.
#[test]
fn an_out_of_bounds_extent_or_slot_refuses_bounds_whatever_its_expiry() {
    let (store, entries, _) = written(2);
    let mut past = entries[0].clone();
    past.extents = vec![super::ExtentLocator::new(9, 1).unwrap().bits()];
    past.deadline_ns = u64::from(past.lifetime_ms) * 1_000_000 + 1;
    let slot = named(&entries[1], 9, 8);
    for planted in [past, slot] {
        relaunch(
            &store,
            |storage, _| handed(storage, vec![planted]),
            |storage, volume, control| {
                let before = pristine(storage);
                settle(volume, control);
                refused(
                    storage,
                    volume,
                    control,
                    (MetadataOutcome::Unloadable(LoadRefusal::Bounds), before),
                );
            },
        );
    }
}

/// The stage refuses `Memory` when the engine budget holds one byte less than [`warm_bytes`](super::warm_bytes), with
/// no table write, and loads warm when it holds exactly that; the structures the attempt keeps after the marks, its
/// places, pairs, packed extents and held bitmap, fit the estimate.
#[test]
fn a_budget_one_byte_short_of_the_warm_bytes_refuses_memory() {
    let (store, entries, writer) = written(3);
    for short in [true, false] {
        relaunch(&store, whole(&entries), |storage, volume, control| {
            let assumed = volume.metadata.assumed.as_mut().unwrap();
            let payload_units = storage.pool().descriptor().geometry.payload_units();
            let bytes = super::warm_bytes(&assumed.load, payload_units, split(storage), 0).unwrap();
            volume.budget = EngineBudget::new(bytes - usize::from(short));
            if short {
                let before = pristine(storage);
                settle(volume, control);
                return refused(
                    storage,
                    volume,
                    control,
                    (MetadataOutcome::Unloadable(LoadRefusal::Memory), before),
                );
            }
            reach(volume, control, Stage::Hold);
            let warm = volume.metadata.warm.as_ref().unwrap();
            let kept: usize = (warm.converted.iter())
                .map(|converted| {
                    let extents: usize = converted.extents.iter().map(Vec::capacity).sum();
                    (converted.placed.capacity() + converted.late.capacity())
                        * size_of::<super::Placed>()
                        + extents * size_of::<u64>()
                })
                .sum::<usize>()
                + (warm.pairs.iter()).map(Vec::capacity).sum::<usize>() * size_of::<(u64, u64)>()
                + warm.held.len() * size_of::<u64>();
            assert!(kept <= bytes, "kept {kept} of {bytes} estimated bytes");
            settle(volume, control);
            assert_eq!(units(storage), writer);
        });
    }
}

fn warm_share(storage: &Storage<TestPlatform>, rows: u32) -> (super::Planned, usize) {
    use crate::failover::records::{Ancestry, Layout, NamedCheckpoint};
    let session = crate::storage::ServingAuthority::fixture().session.get();
    let layout = Layout {
        units: super::super::super::owner_fixture::PREFIX_UNITS,
        slots: 3,
        slot_units: 4,
        entries: rows,
    };
    let named = NamedCheckpoint {
        slot: 0,
        session,
        capture: 1,
        units: 2,
    };
    let source = super::WarmSource {
        shard: shard(),
        named,
        cut: 0,
        ancestry: Ancestry::new(&[]).unwrap(),
        layout,
        reader: session,
        coverage: fenced(&[]),
        captures_until: None,
    };
    let unit = super::super::super::IO_UNIT as u32;
    let planned = super::Planned::on(storage, (unit, unit), &source).unwrap();
    let reader = SlotReader::estimate(
        &layout,
        (named, 0, &[]),
        (&planned.limits, planned.destinations),
        (planned.read_len, planned.windows),
    )
    .unwrap();
    (planned, planned.envelope - reader)
}

#[test]
fn the_plan_counts_a_member_for_each_row_up_to_the_pools_slots() {
    let storage = many();
    let slots = storage.pool().descriptor().slot_count as u32;
    let share = |rows| warm_share(&storage, rows).1;
    assert_eq!(share(2 * slots), share(slots), "rows past the slots");
    assert!(share(slots - 1) < share(slots), "rows below the slots");
}

#[test]
fn the_plan_counts_the_windows_its_recovery_limits_fund() {
    let envelope = |windows: usize| {
        let storage = super::sim_tests::storage_changed(|config| {
            let recovery = &mut config.volume.recovery;
            (recovery.input_bytes, recovery.output_bytes) = (windows * 4096, windows * 98_304);
        });
        warm_share(&storage, 8).0.envelope
    };
    let (one, two, most, past) = (envelope(1), envelope(2), envelope(32), envelope(40));
    assert!(
        two - one >= 4096,
        "a second window charge of 4,096 input and 98,304 output bytes adds a window's buffer: {one} {two}"
    );
    assert!(
        most - two >= 30 * 4096,
        "each of thirty more window charges adds a window's buffer: {two} {most}"
    );
    assert_eq!(
        past, most,
        "limits of forty window charges plan the thirty-two windows a reader holds at most"
    );
}

/// With `2 * slots` layout rows, one member per slot fits the warm share and reaches `Stage::Convert`. A load
/// that names each slot in two destinations yields `LoadRefusal::Memory`, leaves `warm.cause` as `None`, and
/// preserves the table.
#[test]
fn a_member_a_slot_stages_within_the_plan_and_two_members_a_slot_refuse_memory() {
    let (store, entries, _) = written_in(many, 1);
    for copies in [1, 2] {
        let load = |storage: &Storage<TestPlatform>, _| {
            let slots = storage.pool().descriptor().slot_count as u64;
            let destinations = warm_share(storage, 1).0.destinations;
            let members = planted(&entries[0], copies * slots, false, 1..);
            let shards = members.chunks(slots as usize).map(|copy| {
                let mut copy = copy.to_vec();
                for (at, (entry, _)) in copy.iter_mut().enumerate() {
                    entry.allocation = (at as u64) << 32 | 1;
                }
                vec![Chunk::holding(&copy)]
            });
            let mut shards: Vec<Vec<Chunk>> = shards.collect();
            shards.resize(destinations, Vec::new());
            SlotLoad::handed(shards)
        };
        relaunch_in(many, &store, &[], load, |storage, volume, control| {
            let slots = storage.pool().descriptor().slot_count as u32;
            volume.budget = EngineBudget::new(warm_share(storage, 2 * slots).1);
            if copies == 1 {
                return reach(volume, control, Stage::Convert);
            }
            let before = pristine(storage);
            settle(volume, control);
            let outcome = MetadataOutcome::Unloadable(LoadRefusal::Memory);
            refused(storage, volume, control, (outcome, before));
            assert_eq!(volume.recovery_report().warm.cause, None);
        });
    }
}

/// A restored entry whose deadline passes after `Live` refuses its lookup `Expired` at residency.
#[test]
fn a_restored_entry_past_its_deadline_at_residency_is_expired() {
    let (store, entries, _) = written(1);
    relaunch(&store, whole(&entries), |storage, volume, control| {
        settle(volume, control);
        live(storage, volume);
        let mut reader = storage.register().unwrap();
        drop(lookup(&mut reader, &key(1), 4).expect("served before its deadline"));
        storage.platform.ticks(&[Some(u64::MAX / 2)]);
        assert!(matches!(
            lookup(&mut reader, &key(1), 4),
            Err(LookupError::Expired)
        ));
    });
}

/// A planted edit of a captured entry, given the payload's unit count.
type Planted = fn(&mut CaptureEntry, u64);

/// An admitted entry the install can neither restore nor show left the retained set refuses the attempt with no table
/// write, so its units are never offered to a fill: a sequence entry, a record wider than the unit cap, a record of
/// another session epoch, a pair whose earliest bound lies past the reading, and a malformed pair, a zero lifetime or
/// a zero deadline beside a nonzero lifetime, refuse `Unrestorable`, and a zero-unit extent and a tail of a whole unit
/// refuse `Bounds`. Expiry, the absent pair and coverage evidence precede the capability refusals: a sequence entry
/// whose deadline lies below the reading's earliest bound, an entry whose pair is `PortableExpiry::ABSENT`, a
/// live-only binding's, and a covered record wider than the unit cap are omitted beside a survivor that serves.
#[test]
fn an_unrestorable_entry_refuses_the_attempt_and_frees_no_unit() {
    let (store, entries, _) = written(2);
    let payload_units = narrow().pool().descriptor().geometry.payload_units();
    let planted = |edit: Planted| {
        let mut entry = entries[0].clone();
        edit(&mut entry, payload_units);
        vec![entry, entries[1].clone()]
    };
    fn at(start: u64, units: u32) -> Vec<u64> {
        vec![super::ExtentLocator::new(start, units).unwrap().bits()]
    }
    let cases: [(Planted, LoadRefusal); 8] = [
        (|entry, _| entry.lifetime_ms = 0, LoadRefusal::Unrestorable),
        (|entry, _| entry.deadline_ns = 0, LoadRefusal::Unrestorable),
        (
            |entry, _| entry.extents.push(entry.extents[0]),
            LoadRefusal::Unrestorable,
        ),
        (
            |entry, units| entry.extents = at(units - 2, 2),
            LoadRefusal::Unrestorable,
        ),
        (
            |entry, _| entry.session += 1 << 32,
            LoadRefusal::Unrestorable,
        ),
        (
            |entry, _| entry.deadline_ns = u64::MAX / 2,
            LoadRefusal::Unrestorable,
        ),
        (|entry, _| entry.extents = at(5, 0), LoadRefusal::Bounds),
        (
            |entry, _| entry.tail = super::IO_UNIT as u16,
            LoadRefusal::Bounds,
        ),
    ];
    for (edit, refusal) in cases {
        let load = planted(edit);
        relaunch(
            &store,
            |storage, _| handed(storage, load),
            |storage, volume, control| {
                assert!(
                    volume.max_units < 2,
                    "a two-unit record passes the unit cap"
                );
                let before = pristine(storage);
                settle(volume, control);
                refused(
                    storage,
                    volume,
                    control,
                    (MetadataOutcome::Unloadable(refusal), before),
                );
            },
        );
    }
    let expired: Planted = |entry, _| {
        entry.extents.push(entry.extents[0]);
        entry.deadline_ns = u64::from(entry.lifetime_ms) * 1_000_000 + 1;
    };
    let absent: Planted = |entry, _| (entry.deadline_ns, entry.lifetime_ms) = (0, 0);
    let wide: Planted = |entry, units| entry.extents = at(units - 2, 2);
    let omitted = [
        (expired, &[][..], (0, 1)),
        (absent, &[][..], (1, 0)),
        (wide, &[entries[0].key][..], (1, 0)),
    ];
    for (edit, covered, counted) in omitted {
        let load = planted(edit);
        relaunch_covered(
            &store,
            covered,
            |storage, _| handed(storage, load),
            |storage, volume, control| {
                settle(volume, control);
                assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
                let warm = volume.metadata.warm.as_ref().unwrap();
                assert_eq!(warm.rows(), 1);
                assert_eq!((warm.omitted, warm.expired), counted);
                live(storage, volume);
                let n = entries[1].key[0];
                assert_eq!(
                    served(storage, volume, control, n),
                    [&key(n)[..4], &[n; 40][..]].concat()
                );
            },
        );
    }
}

/// The omission of an entry whose pair is `PortableExpiry::ABSENT` is read from its stored pair and holds at any
/// reading the load accepts. Under a trusted reading at the writer's time and under one an hour past the other
/// entry's deadline, the absent-pair entry is omitted, its units stay free and its key misses at `Live`; the other
/// entry's fate follows the reading: it restores and serves under the first and is omitted as expired under the
/// second.
#[test]
fn an_absent_pair_is_omitted_at_either_of_two_clock_readings() {
    use super::super::super::portable::scripted::{ScriptedClock, TEST_EARLIEST};
    let (store, mut entries, writer) = written(2);
    (entries[0].deadline_ns, entries[0].lifetime_ms) = (0, 0);
    let past = entries[1].deadline_ns + 3_600 * 1_000_000_000;
    let (absent, other) = (entries[0].key[0], entries[1].key[0]);
    for (earliest, restored) in [(TEST_EARLIEST, true), (past, false)] {
        relaunch(&store, whole(&entries), |storage, volume, control| {
            let (clock, script) = ScriptedClock::with_script();
            script.trusted(earliest, earliest + 2_000_000);
            volume.clock = super::super::clock::Clock::new(clock);
            settle(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            let warm = volume.metadata.warm.as_ref().unwrap();
            let expected = if restored { (1, 1, 0) } else { (0, 1, 1) };
            let counted = (warm.rows(), warm.omitted, warm.expired);
            assert_eq!(counted, expected, "at {earliest}");
            let freed = if restored { 1 } else { 2 };
            assert_eq!(
                (units(storage).0, first_publish(storage, volume)),
                (writer.0, freed),
                "at {earliest}: the omitted entries keep their units until the first Publish returns them"
            );
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            assert!(
                matches!(
                    lookup(&mut reader, &key(absent), 4),
                    Err(LookupError::Missing)
                ),
                "at {earliest}"
            );
            if restored {
                assert_eq!(
                    served(storage, volume, control, other),
                    [&key(other)[..4], &[other; 40][..]].concat()
                );
            } else {
                assert!(matches!(
                    lookup(&mut reader, &key(other), 4),
                    Err(LookupError::Missing)
                ));
            }
        });
    }
}

fn conversion_of(
    storage: &Storage<TestPlatform>,
    volume: &TestVolume<'_, '_>,
    chunks: Vec<Chunk>,
    covered: &[[u8; 32]],
    (contract, sample): (ClockContract, (Option<u64>, Reading)),
) -> super::Convert {
    let (slots, payload_units): (usize, u64) = (4096, 4096);
    let lanes = storage.recovery.helpers as usize;
    super::Convert {
        destination: 0,
        chunks,
        split: super::Split {
            lane: super::super::super::tables::lane_len(slots, lanes),
            band: (payload_units.div_ceil(64) as usize).div_ceil(lanes),
            lanes,
            payload_units,
            slots,
        },
        coverage: fenced(covered),
        contracts: (contract.encode(), contract),
        sample,
        record: storage.record,
        max_units: u64::from(volume.max_units),
        tail_bound: 0,
        places: None,
        writer: volume.authority.session().get(),
    }
}

fn converted_under(
    storage: &Storage<TestPlatform>,
    volume: &TestVolume<'_, '_>,
    entries: &[CaptureEntry],
    covered: &[[u8; 32]],
    clock: (ClockContract, (Option<u64>, Reading)),
) -> super::Converted {
    let chunks = vec![Chunk::holding(&printed(storage, entries))];
    super::convert::<false>(conversion_of(storage, volume, chunks, covered, clock))
}

#[test]
fn the_conversion_counts_an_entry_expired_only_on_a_trusted_verdict_outside_the_coverage() {
    use super::super::super::portable::scripted::TEST_EARLIEST;
    const SECOND: u64 = 1_000_000_000;
    let (store, mut entries, _) = written(2);
    let mark = TEST_EARLIEST + 10 * SECOND;
    (entries[0].deadline_ns, entries[0].lifetime_ms) = (mark + 3_600 * SECOND, 7_200_000);
    let read = |earliest: u64, width: u64| Reading {
        earliest,
        latest: earliest + width,
        trust: Trust::Trusted,
    };
    let sampled = (Some(5 * SECOND), read(mark, 2_000_000));
    let ended = (mark, 1_000);
    relaunch(&store, whole(&entries), |storage, volume, _| {
        let smeared = storage.clock;
        let converted = |pair: (u64, u32), covered: bool, alone: bool, clock| {
            let mut entries = entries.clone();
            (entries[1].deadline_ns, entries[1].lifetime_ms) = pair;
            let key = [entries[1].key];
            let covered = if covered { &key[..] } else { &[][..] };
            let handed = &entries[usize::from(alone)..];
            converted_under(storage, volume, handed, covered, clock)
        };
        let counted = |pair, covered, alone, clock| {
            let out = converted(pair, covered, alone, clock);
            let restored = out.placed.len() + out.late.len();
            (restored, out.omitted, out.expired, out.refusal, out.cause)
        };
        let open = |restored, omitted, expired| (restored, omitted, expired, None, None);
        let rows = [
            ("on the bound", ended, false, open(1, 0, 1)),
            (
                "1 ms above",
                (mark + 1_000_000, 1_000),
                false,
                open(2, 0, 0),
            ),
            ("covered", ended, true, open(1, 1, 0)),
            ("absent", (0, 0), false, open(1, 1, 0)),
        ];
        for (name, pair, covered, counts) in rows {
            let clock = (smeared, sampled);
            assert_eq!(counted(pair, covered, false, clock), counts, "{name}");
        }
        assert_eq!(smeared.scale, ClockScale::UtcSmeared);
        let stepped = ClockContract {
            scale: ClockScale::UtcStepped,
            ..smeared
        };
        let cutoff = mark - SECOND;
        let on = counted((cutoff, 1_000), false, true, (stepped, sampled));
        assert_eq!(on, open(0, 0, 1), "stepped, on the cutoff");
        let above = converted((cutoff + 1, 1_000), false, true, (stepped, sampled));
        let deadlines: Vec<u32> = (above.placed.iter())
            .map(|placed| placed.expires_at_s)
            .collect();
        let kept = (deadlines, above.omitted, above.expired, above.refusal);
        assert_eq!(
            kept,
            (vec![5], 0, 0, None),
            "stepped, 1 ns above the cutoff"
        );
        let refusal = MetadataOutcome::Unloadable(LoadRefusal::Unrestorable);
        let refused = (0, 0, 0, Some(refusal), Some(LoadCause::Clock));
        let wide = storage.clock.max_uncertainty_ns + 1;
        let withheld = [
            (
                "untrusted",
                (Some(5 * SECOND), Reading::untrusted(Untrusted::Missing)),
            ),
            ("unsampled", (None, read(mark, 2_000_000))),
            ("too wide", (Some(5 * SECOND), read(mark, wide))),
        ];
        for (name, sample) in withheld {
            let clock = (smeared, sample);
            assert_eq!(counted(ended, false, true, clock), refused, "{name}");
        }
    });
}

#[test]
fn a_load_of_expired_entries_alone_opens_empty_and_counts_each_expired() {
    let (store, mut entries, _) = written(3);
    for entry in &mut entries {
        entry.deadline_ns = u64::from(entry.lifetime_ms) * 1_000_000 + 1;
    }
    relaunch(&store, whole(&entries), |storage, volume, control| {
        let before = pristine(storage);
        settle(volume, control);
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
        let warm = volume.recovery_record().warm;
        assert_eq!((warm.installed, warm.omitted, warm.expired), (0, 0, 3));
        first_publish(storage, volume);
        assert_eq!((units(storage), resident(storage)), (before, 0));
    });
}

/// An entry the slot decode withholds, here one of another session epoch whose pair has also expired, leaves the load's
/// verdict `Ok`; the stage refuses it `Unrestorable` with no table write, since the load keeps no expiry or coverage
/// evidence for it and its units would otherwise be freed.
#[test]
fn a_slot_entry_the_decode_withholds_refuses_the_stage() {
    let (store, mut entries, _) = written(3);
    entries[1].session += 1 << 32;
    entries[1].deadline_ns = u64::from(entries[1].lifetime_ms) * 1_000_000 + 1;
    relaunch(&store, whole(&entries), |storage, volume, control| {
        let assumed = volume.metadata.assumed.as_ref().unwrap();
        assert_eq!(
            (assumed.load.verdict, assumed.load.slot_withheld),
            (Ok(()), 1)
        );
        let before = pristine(storage);
        settle(volume, control);
        refused(
            storage,
            volume,
            control,
            (
                MetadataOutcome::Unloadable(LoadRefusal::Unrestorable),
                before,
            ),
        );
    });
}

/// A clock the recovery cannot trust withholds every pair, so the stage refuses `Unrestorable` before any helper
/// starts, with no table write, where an omission of every entry would open an empty cache.
#[test]
fn a_mismatched_clock_contract_refuses_the_stage_and_opens_no_empty_cache() {
    let (store, entries, _) = written(3);
    relaunch(&store, whole(&entries), |storage, volume, control| {
        volume.clock = super::super::clock::Clock::new(
            super::super::super::portable::scripted::ScriptedClock::untrusted(),
        );
        let before = pristine(storage);
        settle(volume, control);
        assert!(volume.metadata.helpers.is_none(), "no helper started");
        refused(
            storage,
            volume,
            control,
            (
                MetadataOutcome::Unloadable(LoadRefusal::Unrestorable),
                before,
            ),
        );
    });
}

type Clocked = (
    MetadataOutcome,
    (Option<LoadCause>, Option<ClockReason>),
    u64,
);

fn clocked(
    absent: &[bool],
    build: impl FnOnce(&Storage<TestPlatform>, Vec<CaptureEntry>) -> SlotLoad,
    (untrusted, plant): (bool, bool),
) -> Clocked {
    let (store, mut entries, _) = written(absent.len() as u8);
    for (entry, absent) in entries.iter_mut().zip(absent) {
        if *absent {
            (entry.deadline_ns, entry.lifetime_ms) = (0, 0);
        }
    }
    relaunch(
        &store,
        |storage, _| build(storage, entries),
        |storage, volume, control| {
            if untrusted {
                volume.clock = super::super::clock::Clock::new(
                    super::super::super::portable::scripted::ScriptedClock::untrusted(),
                );
            }
            let before = pristine(storage);
            super::KEPT_PAIRS_ALONE.with(|armed| armed.set(plant));
            settle(volume, control);
            super::KEPT_PAIRS_ALONE.with(|armed| armed.set(false));
            let warm = volume.recovery_record().warm;
            if volume.metadata_outcome() == MetadataOutcome::Open && warm.installed == 0 {
                first_publish(storage, volume);
                assert_eq!((units(storage), resident(storage)), (before, 0));
                let live = volume.begin_replay(storage.feed_contract(), 0);
                assert_eq!(live, Ok(State::Live));
            }
            (
                volume.metadata_outcome(),
                (warm.cause, warm.reason),
                warm.omitted,
            )
        },
    )
}

fn one_chunk(
    storage: &Storage<TestPlatform>,
    entries: &[CaptureEntry],
    dropped: &[usize],
) -> SlotLoad {
    let held = printed(storage, entries);
    let mut shards: Vec<Vec<Chunk>> = vec![Vec::new(); DESTINATIONS];
    let destination = crate::index::reduce(held[0].1, DESTINATIONS);
    shards[destination].push(Chunk::holding(&held).without(dropped));
    SlotLoad::handed(shards)
}

#[test]
fn a_refused_clock_opens_absent_pairs_and_refuses_each_place_of_a_present_pair() {
    use super::super::super::recovery::checkpoint::{Damage, UnitDamage};
    type Build = fn(&Storage<TestPlatform>, Vec<CaptureEntry>) -> SlotLoad;
    type Case = (&'static str, &'static [bool], Build, (bool, bool));
    let cases: [Case; 9] = [
        ("every pair absent", &[true, true], handed, (false, false)),
        (
            "a failed counts unit among whole data units",
            &[true, true],
            |storage, entries| {
                let mut load = handed(storage, entries);
                load.slot_found = 2;
                load.damage = Some(Damage {
                    first: UnitDamage::Chunk { unit: 0 },
                    failed: vec![0],
                    unread: Vec::new(),
                    other: false,
                });
                load
            },
            (false, false),
        ),
        (
            "no entry",
            &[],
            |_, _| SlotLoad::handed(Vec::new()),
            (false, false),
        ),
        ("a kept entry", &[true, false], handed, (true, true)),
        (
            "a dropped entry",
            &[true, false],
            |storage, entries| one_chunk(storage, &entries, &[1]),
            (true, false),
        ),
        (
            "a dropped entry with no kept entry",
            &[false],
            |storage, entries| one_chunk(storage, &entries, &[0]),
            (true, false),
        ),
        (
            "a discarded suffix insert",
            &[true, true],
            |storage, entries| {
                let mut load = handed(storage, entries);
                load.suffix.paired = 1;
                load
            },
            (true, false),
        ),
        (
            "a failed data unit among whole ones",
            &[true, true],
            |storage, entries| {
                let mut load = handed(storage, entries);
                load.slot_found = 2;
                load.damage = Some(Damage {
                    first: UnitDamage::Chunk { unit: 2 },
                    failed: vec![2],
                    unread: Vec::new(),
                    other: false,
                });
                load
            },
            (true, false),
        ),
        (
            "a failed counts unit and a failed data unit among whole entries",
            &[true, true],
            |storage, entries| {
                let mut load = handed(storage, entries);
                load.slot_found = 2;
                load.damage = Some(Damage {
                    first: UnitDamage::Chunk { unit: 0 },
                    failed: vec![0, 2],
                    unread: Vec::new(),
                    other: false,
                });
                load
            },
            (true, false),
        ),
    ];
    let refusal = (
        Some(LoadCause::Clock),
        Some(ClockReason::Other(ClockOther::Provider(
            crate::storage::portable::ProviderCause::new(Untrusted::NoSnapshot)
                .expect("a provider cause"),
        ))),
    );
    for (name, absent, build, (refuses, planted)) in cases {
        let kept = absent.iter().filter(|absent| **absent).count() as u64;
        for (plant, refuses) in [(false, refuses), (true, planted)] {
            let name = format!("{name}, planted: {plant}");
            let (outcome, recorded, omitted) = clocked(absent, build, (true, plant));
            if refuses {
                let opened =
                    "a load under a refused clock opened over a saved pair that is present";
                let unrestorable = MetadataOutcome::Unloadable(LoadRefusal::Unrestorable);
                assert_eq!(
                    (outcome, recorded),
                    (unrestorable, refusal),
                    "{name}: {opened}"
                );
            } else {
                assert_eq!(
                    (outcome, recorded),
                    (MetadataOutcome::Open, (None, None)),
                    "{name}"
                );
                assert_eq!(omitted, kept, "{name}: each kept entry is omitted");
            }
        }
        let (outcome, recorded, _) = clocked(absent, build, (false, false));
        assert_eq!(
            (outcome, recorded),
            (MetadataOutcome::Open, (None, None)),
            "{name}, trusted"
        );
    }
}

#[test]
fn a_torn_counts_unit_opens_a_load_of_absent_pairs_under_a_refused_clock() {
    use super::super::super::IO_UNIT;
    let (store, mut entries, _) = written(2);
    for entry in &mut entries {
        (entry.deadline_ns, entry.lifetime_ms) = (0, 0);
    }
    relaunch(
        &store,
        |storage, reader| {
            let (layout, ck, mut bytes) = slot_image_under(&entries, false, entries[0].session);
            let first = crate::failover::records::FIRST_SLOT_UNIT as usize;
            let unit_0 = (first + ck.slot as usize * layout.slot_units as usize) * IO_UNIT;
            bytes[unit_0 + IO_UNIT - 1] ^= 1;
            let whole = super::super::super::checkpoint::READ_LEN;
            let cap = limits(storage).n_max;
            let read = (&bytes[..], whole, None);
            let load = decoded_from(storage, (&layout, ck, &[]), (reader, cap), read);
            let failed = load.damage.as_ref().map(|damage| damage.failed.clone());
            assert_eq!(
                (load.verdict, failed, load.slot_found),
                (Ok(()), Some(vec![0]), 2),
                "premise: the decode loses the counts unit alone"
            );
            load
        },
        |storage, volume, control| {
            volume.clock = super::super::clock::Clock::new(
                super::super::super::portable::scripted::ScriptedClock::untrusted(),
            );
            let before = pristine(storage);
            settle(volume, control);
            let warm = volume.recovery_record().warm;
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(
                (warm.installed, warm.omitted, warm.failed_units, warm.cause),
                (0, 2, 1, None)
            );
            first_publish(storage, volume);
            assert_eq!((units(storage), resident(storage)), (before, 0));
        },
    );
}

type RowEnd = (MetadataOutcome, Option<LoadCause>, (u64, u64, u64));

fn row_ended(
    (make, store): (fn() -> Storage<TestPlatform>, &Media),
    load: impl FnOnce(&Storage<TestPlatform>, u64) -> SlotLoad,
    covered: &[[u8; 32]],
    untrusted: bool,
) -> RowEnd {
    relaunch_in(make, store, covered, load, |storage, volume, control| {
        if untrusted {
            volume.clock = super::super::clock::Clock::new(
                super::super::super::portable::scripted::ScriptedClock::untrusted(),
            );
        }
        let before = pristine(storage);
        settle(volume, control);
        let outcome = volume.metadata_outcome();
        if matches!(outcome, MetadataOutcome::Unloadable(_)) {
            refused(storage, volume, control, (outcome, before));
        }
        let warm = volume.recovery_record().warm;
        assert_eq!(
            warm.reason.is_some(),
            warm.cause == Some(LoadCause::Clock),
            "a clock reason stands beside the cause `Clock` alone"
        );
        (
            outcome,
            warm.cause,
            (warm.installed, warm.omitted, warm.expired),
        )
    })
}

#[test]
fn a_checkpoint_row_that_no_writer_makes_is_omitted_as_a_sound_row_is_or_refused_at_the_conversion()
{
    use super::super::super::recovery::LoadCause::{Clock, Limit, Saved};
    let (store, written, _) = written(2);
    let ended = |entries: &[CaptureEntry], covered: &[[u8; 32]]| {
        row_ended((narrow, &store), whole(entries), covered, false)
    };
    let edited = |edit: fn(&mut CaptureEntry)| {
        let mut entries = written.clone();
        edit(&mut entries[0]);
        entries
    };
    let malformed = edited(|entry| (entry.deadline_ns, entry.lifetime_ms) = (5_000_000_000, 0));
    let unissued = edited(|entry| entry.allocation &= !0xFFFF_FFFF);
    let stepped = edited(|entry| {
        entry.allocation &= !0xFFFF_FFFF;
        entry.deadline_ns = u64::MAX / 2;
    });
    let unpaired = edited(|entry| {
        entry.allocation &= !0xFFFF_FFFF;
        (entry.deadline_ns, entry.lifetime_ms) = (0, 0);
    });
    let lapsed = edited(|entry| {
        entry.allocation &= !0xFFFF_FFFF;
        entry.deadline_ns = u64::from(entry.lifetime_ms) * 1_000_000 + 1;
    });
    let open = |installed, omitted| (MetadataOutcome::Open, None, (installed, omitted, 0));
    assert_eq!(
        ended(&malformed, &[]),
        (
            MetadataOutcome::Unloadable(LoadRefusal::Unrestorable),
            Some(Saved),
            (0, 0, 0)
        ),
        "a kept row of a malformed pair is refused at the conversion"
    );
    assert_eq!(
        ended(&malformed, &[malformed[0].key]),
        open(1, 1),
        "a row of a malformed pair whose key the coverage holds is omitted as a sound covered row is"
    );
    assert_eq!(
        ended(&unpaired, &[]),
        open(1, 1),
        "a row of the incarnation 0 with the absent pair is omitted as a sound row of that pair is"
    );
    assert_eq!(
        ended(&unissued, &[]),
        (
            MetadataOutcome::Unloadable(LoadRefusal::Unrestorable),
            Some(Saved),
            (0, 0, 0)
        ),
        "a kept row of the incarnation 0 with a present pair is refused at the conversion"
    );
    assert_eq!(
        ended(&unissued, &[unissued[0].key]),
        open(1, 1),
        "a row of the incarnation 0 whose key the coverage holds is omitted as a sound covered row is"
    );
    assert_eq!(
        ended(&stepped, &[]),
        (
            MetadataOutcome::Unloadable(LoadRefusal::Unrestorable),
            Some(Clock),
            (0, 0, 0)
        ),
        "a kept row of the incarnation 0 whose pair a backward step withholds holds the load as a sound row of that pair does"
    );
    assert_eq!(
        ended(&lapsed, &[]),
        (MetadataOutcome::Open, None, (1, 0, 1)),
        "a row of the incarnation 0 whose own deadline ended is counted as a sound ended row is"
    );
    assert_eq!(
        ended(&written, &[]),
        open(2, 0),
        "control: the rows as their writer made them open"
    );
    let held = (
        MetadataOutcome::Unloadable(LoadRefusal::Unrestorable),
        Some(Clock),
        (0, 0, 0),
    );
    assert_eq!(
        row_ended((narrow, &store), whole(&unissued), &[], true),
        held,
        "control of the stage: under a refused clock it holds a kept row of the incarnation 0 with a present pair \
         for the clock, ahead of the conversion"
    );
    let mut absent = unpaired.clone();
    (absent[1].deadline_ns, absent[1].lifetime_ms) = (0, 0);
    assert_eq!(
        row_ended((narrow, &store), whole(&absent), &[], true),
        open(0, 2),
        "control of the stage: under a refused clock a load of absent pairs opens also where a row is of the incarnation 0"
    );
    let (crowded, three, _) = self::written(3);
    let mut kept = three.clone();
    kept[0].allocation &= !0xFFFF_FFFF;
    let past = |entries: &[CaptureEntry]| {
        let load = entries.to_vec();
        row_ended(
            (two_units_usable, &crowded),
            |storage, _| handed(storage, load),
            &[],
            false,
        )
    };
    assert_eq!(
        past(&three),
        (
            MetadataOutcome::Unloadable(LoadRefusal::Units),
            Some(Limit),
            (0, 0, 0)
        ),
        "premise: three restored units of sound rows pass the two usable ones at the marks"
    );
    assert_eq!(
        past(&kept),
        (
            MetadataOutcome::Unloadable(LoadRefusal::Unrestorable),
            Some(Saved),
            (0, 0, 0)
        ),
        "a kept row of the incarnation 0 is refused at the conversion, ahead of the unit total of a set past the capacity"
    );
    let mut several = unissued.clone();
    let second = several[0].extents[0];
    several[0].extents.push(second);
    assert_eq!(
        row_ended(
            (narrow, &store),
            |storage, _| handed(storage, several),
            &[],
            false
        ),
        (
            MetadataOutcome::Unloadable(LoadRefusal::Unrestorable),
            Some(Limit),
            (0, 0, 0)
        ),
        "a kept row of the incarnation 0 of two extents answers by its extent count, as a sound row of two extents does"
    );
}

fn two_units_usable() -> Storage<TestPlatform> {
    storage_with(|volume| {
        let payload =
            (volume.raw_bytes / super::super::super::IO_UNIT) as u64 - volume.metadata_units;
        volume.reserve_units = payload - 2;
    })
}

#[test]
fn a_load_past_the_unit_capacity_waits_for_the_clock_and_a_trusted_reading_opens_it_or_refuses_its_units()
 {
    use super::super::super::extent::ExtentLocator;
    use super::super::super::portable::scripted::{ScriptedClock, TEST_EARLIEST};
    use super::super::super::recovery::LoadCause::{Clock, Limit};
    use crate::host::fallback::{Account, Held, Verdict, decide};
    let (store, mut alive, _) = written(4);
    let units = alive.iter().flat_map(|entry| &entry.extents);
    let units = units.map(|&bits| ExtentLocator::from_bits(bits).len_units());
    assert!(
        units.eq([1, 1, 1, 1])
            && (alive.iter())
                .all(|entry| entry.lifetime_ms > 0 && entry.deadline_ns > TEST_EARLIEST + 2_000_000),
        "premise: four entries of one unit each, whose pairs outlive the fixture's reading: {alive:?}"
    );
    alive.sort_by_key(CaptureEntry::slot);
    let fourth = alive.pop().expect("premise: four entries");
    assert!(
        alive.windows(2).all(|pair| pair[0].slot() < pair[1].slot()),
        "premise: the three entries of the loads ascend by slot: {alive:?}"
    );
    let mut lapsed = alive.clone();
    (lapsed[0].deadline_ns, lapsed[0].lifetime_ms) = (TEST_EARLIEST - 1, 1_000);
    let mut mixed = lapsed.clone();
    mixed.push(fourth.clone());
    let within = |at: usize| {
        let mut passing = alive.clone();
        (passing[at].deadline_ns, passing[at].lifetime_ms) = (TEST_EARLIEST + 1_000_000, 1_000);
        passing
    };
    let passing = within(0);
    let mut rounded = alive.clone();
    (rounded[0].deadline_ns, rounded[0].lifetime_ms) = (TEST_EARLIEST + 2_001_000, 1_000);
    let mut crowded = passing.clone();
    crowded.push(fourth.clone());
    let mut paired = passing.clone();
    paired.push(fourth);
    (paired[3].deadline_ns, paired[3].lifetime_ms) = (TEST_EARLIEST + 1_000_000, 1_000);
    let ended_as = |entries: &[CaptureEntry], untrusted: bool, pieces: Pieces| {
        relaunch_in(
            two_units_usable,
            &store,
            &[],
            |storage, _| match pieces {
                Pieces::Routed => handed(storage, entries.to_vec()),
                Pieces::Apart => {
                    let mut shards: Vec<Vec<Chunk>> = vec![Vec::new(); DESTINATIONS];
                    for (destination, held) in printed(storage, entries).into_iter().enumerate() {
                        shards[destination].push(Chunk::holding(&[held]));
                    }
                    SlotLoad::handed(shards)
                }
                Pieces::Descending => {
                    let mut held = printed(storage, entries);
                    held.reverse();
                    let mut shards: Vec<Vec<Chunk>> = vec![Vec::new(); DESTINATIONS];
                    shards[0].push(Chunk::holding(&held));
                    SlotLoad::handed(shards)
                }
            },
            |storage, volume, control| {
                if untrusted {
                    volume.clock = super::super::clock::Clock::new(ScriptedClock::untrusted());
                }
                let before = pristine(storage);
                settle(volume, control);
                let outcome = volume.metadata_outcome();
                if outcome != MetadataOutcome::Open {
                    refused(storage, volume, control, (outcome, before));
                }
                let warm = volume.recovery_record().warm;
                let verdict = decide(&Account {
                    outcome,
                    cause: warm.cause,
                    unread_units: warm.unread_units,
                    failed_read: warm.failed_reads.any,
                    unread_blocks: warm.suffix_missed,
                    authority: crate::failover::serving::State::Recovering,
                    identity: true,
                    covered: true,
                    cold_root: true,
                    spent: false,
                });
                (
                    outcome,
                    warm.cause,
                    (volume.recovery.warm_droppable(), verdict),
                    (warm.installed, warm.omitted, warm.expired),
                )
            },
        )
    };
    let ended =
        |entries: &[CaptureEntry], untrusted: bool| ended_as(entries, untrusted, Pieces::Routed);
    let held = (
        MetadataOutcome::Unloadable(LoadRefusal::Unrestorable),
        Some(Clock),
        (false, Verdict::Hold(Held::Cause)),
        (0, 0, 0),
    );
    assert_eq!(
        (ended(&alive, true), ended(&lapsed, true)),
        (held, held),
        "under a refused clock each load, which holds a present pair, is held for the clock"
    );
    let past = (
        MetadataOutcome::Unloadable(LoadRefusal::Units),
        Some(Limit),
        (true, Verdict::Drop),
    );
    assert_eq!(
        ended(&alive, false),
        (past.0, past.1, past.2, (0, 0, 0)),
        "control: under a trusted reading three restored units of live entries pass the two usable ones, ahead \
         of any table write, and the fallback's verdict over that account, each other gate met, drops"
    );
    assert_eq!(
        ended(&lapsed, false),
        (
            MetadataOutcome::Open,
            None,
            (false, Verdict::Hold(Held::Outcome)),
            (2, 0, 1)
        ),
        "under a trusted reading that omits the lapsed entry the two restored units fill the two usable ones"
    );
    let waits = (
        MetadataOutcome::Unloadable(LoadRefusal::Units),
        None,
        (false, Verdict::Hold(Held::Cause)),
        (0, 0, 0),
    );
    assert_eq!(
        ended(&passing, false),
        waits,
        "an entry whose deadline lies inside the reading's bounds restores as an expired member and keeps its \
         unit, so three restored units pass the two usable ones; the two units of the live entries fit, so \
         the refusal names no cause and the fallback's verdict holds on it"
    );
    for at in 0..3 {
        assert_eq!(
            ended_as(&within(at), false, Pieces::Apart),
            waits,
            "with each entry in a conversion piece of its own and entry {at} the expired member, the unit of \
             that piece is taken off the total of the three pieces"
        );
    }
    assert_eq!(
        ended_as(&passing, false, Pieces::Descending),
        waits,
        "with the three entries in one piece in descending slot order, the expired member is the last of the \
         piece's late entries, and its unit is taken off the total as an ascending entry's is"
    );
    assert_eq!(
        ended_as(&paired, false, Pieces::Descending),
        waits,
        "four entries in one piece in descending slot order, the first and the last of them expired members: \
         one stands in the piece's ascending run and one among its late entries, and the four restored units \
         less the two of both fit the two usable ones, where the units of one of them alone leave three"
    );
    assert_eq!(
        ended(&rounded, false),
        waits,
        "an entry whose deadline lies a microsecond past the reading's latest bound reads expired by the \
         rounding to the sample's whole second alone and is kept as an expired member, and its unit is taken \
         off the total as well"
    );
    assert_eq!(
        ended(&crowded, false),
        (past.0, past.1, past.2, (0, 0, 0)),
        "control: three live entries beside the expired member pass the two usable units by themselves, so \
         the refusal keeps the cause `Limit` and the fallback's verdict drops"
    );
    assert_eq!(
        ended(&mixed, false),
        (past.0, past.1, past.2, (0, 0, 1)),
        "three restored units beside one omitted entry pass the two usable ones"
    );
}

#[derive(Clone, Copy)]
enum Pieces {
    Routed,
    Apart,
    Descending,
}

/// A load of no destination and a load whose every entry the coverage covers each commit an empty restored set: the
/// volume opens with no resident slot and pristine units, and replay of zero rows reaches `Live`.
#[test]
fn a_load_with_nothing_to_restore_opens_empty_and_reaches_live() {
    let (store, entries, _) = written(2);
    let keys = [entries[0].key, entries[1].key];
    for (covered, empty) in [(&[][..], true), (&keys[..], false)] {
        relaunch_covered(
            &store,
            covered,
            |storage, reader| match empty {
                true => handed(storage, Vec::new()),
                false => decoded(storage, &entries, reader, false),
            },
            |storage, volume, control| {
                if empty {
                    volume
                        .metadata
                        .assumed
                        .as_mut()
                        .unwrap()
                        .load
                        .shards
                        .clear();
                }
                let before = pristine(storage);
                settle(volume, control);
                assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open, "{empty}");
                first_publish(storage, volume);
                assert_eq!((units(storage), resident(storage)), (before, 0), "{empty}");
                assert_eq!(
                    volume.begin_replay(storage.feed_contract(), 0),
                    Ok(State::Live),
                    "{empty}"
                );
            },
        );
    }
}

/// The install's insertion-clock preflight lets the clock reach `u64::MAX`, as the one-at-a-time install does, and
/// refuses `Slot` with no table write only when the reservation would pass it.
#[test]
fn an_install_reaching_the_last_insertion_step_loads_and_one_past_it_refuses() {
    let (store, entries, _) = written(3);
    for (clock, loads) in [(u64::MAX - 3, true), (u64::MAX - 2, false)] {
        relaunch(&store, whole(&entries), |storage, volume, control| {
            reach(volume, control, Stage::Install);
            let pool = storage.live_pool().unwrap();
            pool.insert_step
                .store(clock, std::sync::atomic::Ordering::Relaxed);
            let before = units(storage);
            settle(volume, control);
            if loads {
                assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
                assert_eq!(
                    pool.insert_step.load(std::sync::atomic::Ordering::Relaxed),
                    u64::MAX
                );
            } else {
                assert_eq!(
                    volume.metadata_outcome(),
                    MetadataOutcome::Unloadable(LoadRefusal::Slot)
                );
                assert_eq!((units(storage), resident(storage)), (before, 0));
            }
        });
    }
}

/// A poisoned index shard gate never reopens, so publication ends the attempt `MetadataFailed` within a bounded number
/// of ticks instead of retrying every tick, with fills closed and no device command.
#[test]
fn a_poisoned_shard_gate_ends_publication_metadata_failed() {
    let (store, entries, _) = written(3);
    relaunch(&store, whole(&entries), |storage, volume, control| {
        reach(volume, control, Stage::Publish);
        super::super::super::attempt_tests::gate(storage)
            .try_lock()
            .unwrap()
            .poison();
        for _ in 0..4 {
            tick(volume, control);
        }
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::MetadataFailed);
        assert_ne!(volume.readiness(), State::Loaded);
        assert_eq!(
            past_the_root_gate(volume, control),
            0,
            "no device command past the root gate"
        );
    });
}

/// Records of one, two and three units restore on the wide storage: the allocator's free and placeable units equal
/// the writer's, one slot is resident per entry, and each key serves its exact bytes at `Live`.
#[test]
fn records_spanning_several_units_restore_their_exact_bytes() {
    let lens = [40, 5000, 9000];
    let (store, entries, writer) = written_bodies(wide, &lens);
    assert!(
        entries
            .iter()
            .any(|entry| { super::ExtentLocator::from_bits(entry.extents[0]).len_units() == 3 })
    );
    relaunch_in(
        wide,
        &store,
        &[],
        whole(&entries),
        |storage, volume, control| {
            settle(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!((units(storage), resident(storage)), (writer, 3));
            live(storage, volume);
            for (n, len) in (1..).zip(lens) {
                assert_eq!(
                    served(storage, volume, control, n),
                    [&key(n)[..4], &vec![n; len][..]].concat(),
                    "key {n}"
                );
            }
        },
    );
}

/// Coverage omits an entry only at a covered version: entries at version 5 are omitted, their units free, under an
/// interval holding 5, and restore at version 5 under intervals that end below it or start above it. An entry at
/// version 0 is judged by key as FILL admission judges it, so any interval of its key omits it.
#[test]
fn coverage_omits_an_entry_only_at_a_covered_version() {
    let (store, mut entries, writer) = written(2);
    let keys = [entries[0].key, entries[1].key];
    let cases = [
        (5, (4, 6), true),
        (5, (0, 4), false),
        (5, (6, 9), false),
        (0, (5, 9), true),
    ];
    for (version, interval, covered) in cases {
        for entry in &mut entries {
            entry.version = version;
        }
        let load = entries.clone();
        relaunch_under(
            narrow,
            &store,
            fenced_over(&keys, interval),
            |storage, _| handed(storage, load),
            |storage, volume, control| {
                settle(volume, control);
                assert_eq!(
                    volume.metadata_outcome(),
                    MetadataOutcome::Open,
                    "{interval:?}"
                );
                let warm = volume.metadata.warm.as_ref().unwrap();
                let restored = if covered { 0 } else { 2 };
                assert_eq!(
                    (warm.rows(), warm.omitted),
                    (restored, 2 - restored),
                    "{interval:?}"
                );
                let freed = if covered { 2 } else { 0 };
                assert_eq!(
                    (units(storage).0, first_publish(storage, volume)),
                    (writer.0, freed),
                    "{interval:?}: the omitted entries keep their units until the first Publish returns them"
                );
                if covered {
                    return;
                }
                live(storage, volume);
                storage.start_capture(1024, true, 1024).unwrap();
                let versions: Vec<u64> = drain(storage).iter().map(|entry| entry.version).collect();
                assert_eq!(
                    versions,
                    vec![version; restored as usize],
                    "{interval:?}: the installed version"
                );
            },
        );
    }
}

/// A capture of a warm-loaded volume at `Live` drains the entries the writer captured, field for field, and a
/// relaunch from that capture serves them again; the warm load requires the tenure's suffix, so an invalidation of a
/// restored key refuses `History` before the log opens and the key still serves.
#[test]
fn a_warm_loaded_volume_captures_the_entries_it_restored() {
    let (store, mut entries, _) = written(3);
    let fields = |entry: &CaptureEntry| {
        (
            entry.key,
            entry.allocation,
            entry.session,
            entry.version,
            (entry.deadline_ns, entry.lifetime_ms, entry.tail),
            entry.extents.clone(),
        )
    };
    let mut recaptured = relaunch(&store, whole(&entries), |storage, volume, control| {
        settle(volume, control);
        live(storage, volume);
        storage.start_capture(1024, true, 1024).unwrap();
        drain(storage)
    });
    entries.sort_by_key(|entry| entry.key);
    recaptured.sort_by_key(|entry| entry.key);
    assert_eq!(
        recaptured.iter().map(fields).collect::<Vec<_>>(),
        entries.iter().map(fields).collect::<Vec<_>>()
    );
    relaunch(&store, whole(&recaptured), |storage, volume, control| {
        settle(volume, control);
        live(storage, volume);
        assert_eq!(
            served(storage, volume, control, 2),
            [&key(2)[..4], &[2; 40][..]].concat()
        );
        let mut budget = super::super::super::budget::WorkBudget::new(1 << 20);
        assert_eq!(
            storage.invalidate(&key(2), 4, &mut budget).err(),
            Some(super::super::super::InvalidateError::History)
        );
        assert_eq!(
            served(storage, volume, control, 2),
            [&key(2)[..4], &[2; 40][..]].concat()
        );
    });
}

/// A pool gate another holder keeps at the hold, an install or the commit, and a capture lock another holder keeps at
/// an install, leave the stage, the lane cursors and the tables as they were for the tick; once released the load
/// opens. The install's try of a held capture lock raises the pool's count of lost tries by one, and a held pool gate
/// raises none. A poisoned capture lock ends the install `MetadataFailed` with no slot installed and no count raised.
#[test]
fn a_held_pool_gate_or_capture_lock_defers_the_stage_and_a_poisoned_lock_fails_it() {
    let (store, entries, writer) = written(3);
    for (at, capture) in [
        (Stage::Hold, false),
        (Stage::Install, false),
        (Stage::Commit, false),
        (Stage::Install, true),
    ] {
        relaunch(&store, whole(&entries), |storage, volume, control| {
            reach(volume, control, at);
            let pool = storage.live_pool().unwrap();
            let before = (units(storage), resident(storage));
            let cursors = progress(volume);
            let lost = storage.capture_lost();
            if capture {
                let held = pool.capture_lock().unwrap();
                volume.warm_step();
                drop(held);
            } else {
                let held = pool.try_lock_quiet().unwrap();
                volume.warm_step();
                held.release();
            }
            assert_eq!(stage(volume), Some(at), "{at:?} {capture}");
            assert_eq!(
                storage.capture_lost() - lost,
                usize::from(capture),
                "{at:?} {capture}: the tries of the capture lock that the step lost"
            );
            assert_eq!(
                (units(storage), resident(storage)),
                before,
                "{at:?} {capture}"
            );
            assert_eq!(progress(volume), cursors);
            settle(volume, control);
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Open,
                "{at:?} {capture}"
            );
            assert_eq!(units(storage), writer);
        });
    }
    relaunch(&store, whole(&entries), |storage, volume, control| {
        reach(volume, control, Stage::Install);
        let pool = storage.live_pool().unwrap();
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = pool.capture_lock().unwrap();
            panic!("a planted capture-lock holder panic");
        }));
        assert!(poisoned.is_err());
        let before = units(storage);
        let lost = storage.capture_lost();
        volume.warm_step();
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::MetadataFailed);
        assert_eq!((units(storage), resident(storage)), (before, 0));
        assert_eq!(
            storage.capture_lost(),
            lost,
            "a poisoned lock is no lost try"
        );
    });
}

/// The volume's helpers run unparked: the conversions and the commit's free jobs run on helper threads, the load
/// opens and serves, and dropping the volume waits for the free jobs.
#[test]
fn unparked_helpers_convert_and_free_a_warm_load() {
    let (store, entries, writer) = written(3);
    relaunch(&store, whole(&entries), |storage, volume, control| {
        PARK.with(|park| park.set(false));
        for _ in 0..256 {
            if !volume.readiness().initializing() {
                break;
            }
            control.tick(64);
            let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
            std::thread::yield_now();
        }
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
        assert_eq!(units(storage), writer);
        live(storage, volume);
        assert_eq!(
            served(storage, volume, control, 1),
            [&key(1)[..4], &[1; 40][..]].concat()
        );
    });
}

/// A withdrawal whose compare-and-swap lands inside the commit's hold, after the hold read `Loading`, leaves the word
/// `Withheld`: the commit's `LoadComplete` changes nothing, the volume does not open, and a stale `LoadComplete`
/// reopens nothing.
#[test]
fn a_withdrawal_landing_inside_the_commit_hold_keeps_the_attempt_withheld() {
    let (store, entries, _) = written(3);
    relaunch(&store, whole(&entries), |storage, volume, control| {
        reach(volume, control, Stage::Commit);
        assert!(
            !volume.warm_decided(),
            "a staged load awaiting its commit has no deciding result"
        );
        super::WITHDRAW_AT_COMMIT.with(|at| at.set(true));
        volume.warm_step();
        super::WITHDRAW_AT_COMMIT.with(|at| at.set(false));
        assert!(
            !volume.warm_decided(),
            "a load the withdrawal stopped at its commit has no deciding result"
        );
        assert_eq!(volume.readiness(), State::Withheld);
        assert_ne!(volume.metadata_outcome(), MetadataOutcome::Open);
        assert_eq!(
            storage.readiness.apply(Event::LoadComplete),
            Ok(State::Withheld)
        );
        assert_eq!(writes(control), 0);
    });
}

/// The resident slots the pool's slot words name, counted word by word.
fn resident_words(storage: &Storage<TestPlatform>) -> usize {
    let resident = super::super::super::tables::SlotState::Resident.bits();
    (storage.live_pool().unwrap().records().iter())
        .filter(|record| {
            record.ident.load(std::sync::atomic::Ordering::Relaxed) & resident == resident
        })
        .count()
}

/// On four lanes: a duplicate slot in lane 1 refuses `Slot` while the other lanes install, and the folded ledger
/// counts exactly the slot words that read resident; a worker of lane 2 that panics poisons the gate while the other
/// lanes complete; and two keys of one fingerprint in lanes 0 and 2 of one destination end `Collided` before any
/// table write.
#[test]
fn failures_in_one_lane_of_several_fold_or_fail_closed() {
    let (store, entries, _) = written_in(many, 200);
    let lane = |entry: &CaptureEntry| entry.slot() / 128;
    let in_lane = |k: usize| {
        entries
            .iter()
            .find(|entry| lane(entry) == k)
            .unwrap()
            .clone()
    };
    let mut twin = named(&in_lane(1), 250, 0);
    twin.allocation = in_lane(1).allocation;
    twin.extents = vec![super::ExtentLocator::new(500, 1).unwrap().bits()];
    let mut planted = entries.clone();
    planted.push(twin);
    relaunch_in(
        many,
        &store,
        &[],
        |storage, _| handed(storage, planted),
        |storage, volume, control| {
            settle(volume, control);
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Unloadable(LoadRefusal::Slot)
            );
            let installed = resident(storage);
            assert!(installed > 1, "the other lanes installed");
            assert_eq!(
                installed,
                resident_words(storage),
                "the fold counts every installed slot"
            );
        },
    );
    relaunch_in(
        many,
        &store,
        &[],
        whole(&entries),
        |storage, volume, control| {
            reach(volume, control, Stage::Install);
            let slot = in_lane(2).slot();
            storage.live_pool().unwrap().records()[slot]
                .ident
                .store(u64::MAX, std::sync::atomic::Ordering::Relaxed);
            // The planted slot's lane reaches it within a few install runs.
            for _ in 0..16 {
                if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
                    break;
                }
                tick(volume, control);
            }
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::MetadataFailed);
            assert!(matches!(
                storage.live_pool().unwrap().try_lock_quiet(),
                Err(super::super::super::gate::GateError::Poisoned)
            ));
            assert_eq!(
                past_the_root_gate(volume, control),
                0,
                "no device command past the root gate"
            );
        },
    );
    let (first, third) = (in_lane(0), in_lane(2));
    relaunch_in(
        many,
        &store,
        &[],
        |storage, _| {
            let mut load = handed(storage, vec![first, third]);
            load.shards[0] = vec![collided(&mut load)];
            load
        },
        |storage, volume, control| {
            let before = pristine(storage);
            settle(volume, control);
            refused(
                storage,
                volume,
                control,
                (MetadataOutcome::Collided, before),
            );
        },
    );
}

/// [`wide`] under the deterministic seam that routes keys by their first byte, so a load's shard populations repeat.
fn wide_spread() -> Storage<TestPlatform> {
    let mut storage = wide();
    super::super::super::publish_tests::install_seam(
        &mut storage,
        super::super::super::publish_tests::spread,
    );
    storage
}

/// On two index shards, three destinations and two lanes, publication ticks that meet the second shard's gate in
/// another holder's hands publish each destination's pairs of the first shard, which lead its grouped pairs, and leave
/// the destination's cursor at its first pair of the held shard, inside the pairs of a destination that holds both
/// shards', with the stage at the publication: a destination waiting on the gate keeps no other from its worker. Once
/// the gate is free the workers resume from those cursors and every key serves at `Live`.
#[test]
fn a_publication_worker_stops_at_a_held_shard_gate_and_resumes_from_its_cursor() {
    let (store, entries, _) = written_in(wide_spread, 12);
    relaunch_in(
        wide_spread,
        &store,
        &[],
        whole(&entries),
        |storage, volume, control| {
            reach(volume, control, Stage::Publish);
            let index = storage.index().unwrap();
            let second = crate::index::ShardIndex(1);
            let shard = index.image.shard(second).unwrap();
            // SAFETY: the index mapping is live while the storage is.
            let held = unsafe { shard.gate(&index.mapping) }.try_lock().unwrap();
            // A tick starts a worker for as many pending destinations as lanes, from one destination later each tick.
            for _ in 0..DESTINATIONS {
                tick(volume, control);
                assert_eq!(stage(volume), Some(Stage::Publish));
            }
            let warm = volume.metadata.warm.as_ref().unwrap();
            let stops: Vec<(usize, usize)> = (warm.pairs.iter())
                .map(|pairs| {
                    let free = |pair: &&super::Pair| {
                        let route = index
                            .hasher
                            .reroute_unpaid(pair.fingerprint, &index.geometry);
                        route.map(|route| route.shard()) != Some(second)
                    };
                    let stop = pairs.iter().take_while(free).count();
                    (stop, pairs.len())
                })
                .collect();
            let cursors: Vec<usize> = stops.iter().map(|stop| stop.0).collect();
            assert_eq!(
                warm.published, cursors,
                "each cursor stops at the held shard"
            );
            assert!(
                stops.iter().any(|&(stop, pairs)| 0 < stop && stop < pairs),
                "{stops:?}: a cursor stops inside a destination's pairs"
            );
            held.release();
            settle(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            live(storage, volume);
            for n in (1..).take(entries.len()) {
                assert_eq!(
                    served(storage, volume, control, n),
                    [&key(n)[..4], &[n; 40][..]].concat(),
                    "key {n}"
                );
            }
        },
    );
}

/// The odd multiplier the fabricated fingerprints spread by.
const SPREAD: u64 = 0x9E37_79B9_7F4A_7C15;

/// `count` copies of `entry` under distinct keys and one-unit extents, at slots ascending from 0 or descending to 0,
/// the `n`th with the `n`th of `prints`.
fn planted(
    entry: &CaptureEntry,
    count: u64,
    descending: bool,
    prints: impl Iterator<Item = u64>,
) -> Vec<(CaptureEntry, u64)> {
    let planted = (0..count).zip(prints).map(|(n, print)| {
        let slot = if descending { count - 1 - n } else { n };
        let mut entry = entry.clone();
        entry.key[..8].copy_from_slice(&n.to_le_bytes());
        entry.allocation = slot << 32 | 1;
        entry.extents = vec![super::ExtentLocator::new(n, 1).unwrap().bits()];
        (entry, print)
    });
    planted.collect()
}

/// `grouped` advances `destination`'s collision check until completion or the first collision.
fn grouped(
    converted: &[super::Converted],
    checked: (
        &(crate::index::KeyHasher, crate::index::ValidatedIndex),
        &(Vec<usize>, usize),
    ),
    destination: usize,
) -> (super::Pairs, bool) {
    let (mut marks, mut pairs) = (super::Marks::default(), Vec::new());
    let mut collided = false;
    while !collided && marks.grouped == 0 {
        collided = marks.group(converted, checked, (destination, &mut pairs));
    }
    (pairs, collided)
}

/// The conversion of one destination holding `held` in two chunks, the second starting a quarter in, and the
/// destination's collision check, run inline on the measuring thread over 4,096 slots and payload units: the
/// conversion, the destination's publication pairs, the bytes the two allocated at their peak and the
/// [`warm_bytes`](super::warm_bytes) of its load.
fn measured(
    storage: &Storage<TestPlatform>,
    volume: &mut TestVolume<'_, '_>,
    held: &[(CaptureEntry, u64)],
) -> (super::Converted, super::Pairs, usize, usize) {
    let (first, second) = held.split_at(held.len() / 4);
    let chunks = vec![Chunk::holding(first), Chunk::holding(second)];
    let one = SlotLoad::handed(vec![chunks.clone()]);
    let index = storage.index().unwrap();
    let clock = (storage.clock, volume.recovery_sample());
    let job = conversion_of(storage, volume, chunks, &[], clock);
    let payload_units = job.split.payload_units;
    let routing = (index.hasher.clone(), index.geometry.clone());
    let groups = super::groups_of(&index.geometry);
    let bytes = super::warm_bytes(&one, payload_units, split(storage), 0).unwrap();
    let live = crate::instrument::live_bytes();
    crate::instrument::reset_peak();
    let converted = super::convert::<false>(job);
    let (pairs, collided) = grouped(std::slice::from_ref(&converted), (&routing, &groups), 0);
    let peak = crate::instrument::peak_bytes().wrapping_sub(live);
    let mut converted = converted;
    if collided {
        converted.refusal = Some(MetadataOutcome::Collided);
    }
    (converted, pairs, peak, bytes)
}

/// The conversion of one destination of 2,048 entries in two chunks over four lanes and its collision check allocate
/// at most [`warm_bytes`](super::warm_bytes) of its load at their peak, the places, packed extents, publication pairs
/// and the check's scratch included, whether the entries ascend by slot, so every place joins the ascending run, or
/// descend, so every place after the first is late under one reservation of exactly their count; the late places
/// leave by lane and, within a lane, in the load's order across the chunks, and the pairs leave grouped by index
/// shard and bucket run over more groups than shards.
#[test]
fn a_conversion_peak_fits_the_warm_bytes_estimate() {
    let (store, entries, _) = written_in(many, 1);
    relaunch_in(many, &store, &[], whole(&entries), |storage, volume, _| {
        for descending in [false, true] {
            let prints = (0u64..).map(|n| n.wrapping_mul(SPREAD) | 1);
            let held = planted(&entries[0], 2048, descending, prints);
            let (converted, pairs, peak, bytes) = measured(storage, volume, &held);
            assert_eq!(converted.refusal, None);
            assert!(
                peak <= bytes,
                "peak {peak} of {bytes} estimated bytes, descending {descending}"
            );
            let ascending = converted.placed.len();
            assert_eq!(ascending, if descending { 1 } else { 2048 });
            let late = (converted.late.len(), converted.late.capacity());
            assert_eq!(late, (2048 - ascending, 2048 - ascending));
            assert!(converted.placed.is_sorted_by_key(|placed| placed.slot));
            // The load's order within a lane is descending slots here.
            let lane = 4096 / storage.recovery.helpers as usize;
            let order = |placed: &super::Placed| {
                (placed.slot as usize / lane, std::cmp::Reverse(placed.slot))
            };
            assert!(converted.late.is_sorted_by_key(order));
            let index = storage.index().unwrap();
            let (offsets, groups) = super::groups_of(&index.geometry);
            let routing = (index.hasher.clone(), index.geometry.clone());
            let group = |pair: &super::Pair| super::group_of(&routing, &offsets, pair.fingerprint);
            assert_eq!(pairs.len(), 2048);
            assert!(pairs.is_sorted_by_key(group));
            let held: std::collections::BTreeSet<usize> = pairs.iter().map(group).collect();
            assert!(
                held.len() > index.geometry.enabled().len() && held.len() <= groups,
                "{} of {groups} groups hold pairs",
                held.len()
            );
        }
    });
}

/// A scoped warm worker runs on the CPU set `spread` gives it, apart from the owner's CPU, whatever set the owner
/// thread runs on.
#[test]
#[cfg(not(loom))]
fn scoped_workers_of_a_pinned_owner_run_on_the_given_cpus() {
    use super::super::CpuSet;
    let allowed = CpuSet::current().unwrap();
    let mut cpus = allowed.cpus();
    let (Some(owner), Some(_)) = (cpus.next(), cpus.next()) else {
        panic!("the test needs two allowed CPUs, found {allowed:?}");
    };
    let mut apart = allowed;
    apart.remove(owner);
    // SAFETY: `pthread_self` reads the calling thread's handle.
    let this = unsafe { libc::pthread_self() };
    // SAFETY: `this` names the calling thread, which stays live for each call.
    unsafe { CpuSet::from_cpus(&[owner]).unwrap().apply(this) }.unwrap();
    let placed = super::spread(
        vec![(), ()],
        |_| true,
        &apart,
        |_, ()| CpuSet::current().unwrap(),
    );
    // SAFETY: as above.
    unsafe { allowed.apply(this) }.unwrap();
    assert!(placed.iter().all(|set| *set == Some(apart)), "{placed:?}");
}

/// A share that holds no work runs on the thread that called `spread`, on that thread's CPU, while a share that holds
/// work runs on a scoped worker on the given CPU set; a share with no work that panics yields `None` beside the other
/// shares' results, as a worker's panic does.
#[test]
#[cfg(not(loom))]
fn a_share_with_no_work_runs_on_the_calling_thread_and_its_panic_is_contained() {
    use super::super::CpuSet;
    let allowed = CpuSet::current().unwrap();
    let mut cpus = allowed.cpus();
    let (Some(owner), Some(_)) = (cpus.next(), cpus.next()) else {
        panic!("the test needs two allowed CPUs, found {allowed:?}");
    };
    let (mut apart, pinned) = (allowed, CpuSet::from_cpus(&[owner]).unwrap());
    apart.remove(owner);
    // SAFETY: `pthread_self` reads the calling thread's handle.
    let this = unsafe { libc::pthread_self() };
    // SAFETY: `this` names the calling thread, which stays live for each call.
    unsafe { pinned.apply(this) }.unwrap();
    let caller = std::thread::current().id();
    let ran = super::spread(
        vec![0, 1, 2],
        |k| k == 1,
        &apart,
        |k, share| {
            assert_eq!(k, share, "a share runs under its own position");
            (
                std::thread::current().id() == caller,
                CpuSet::current().unwrap(),
            )
        },
    );
    let contained = super::spread(
        vec![0, 1],
        |k| k == 1,
        &apart,
        |_, share| {
            assert_ne!(share, 0, "a planted panic in the share with no work");
            share
        },
    );
    // SAFETY: as above.
    unsafe { allowed.apply(this) }.unwrap();
    assert_eq!(
        ran,
        [
            Some((true, pinned)),
            Some((false, apart)),
            Some((true, pinned))
        ]
    );
    assert_eq!(contained, [None, Some(1)]);
}

/// A share whose panic payload panics again when dropped yields `None`, on the calling thread and from a scoped
/// worker's join alike, and `spread` returns: each payload's destructor ran once and the second panic ended inside
/// `spread`. On the calling thread `contain` caught the share's panic and forgets the destructor's payload; at the
/// join it caught the destructor's panic and drops that payload, whose destructor records `fuse`.
#[test]
#[cfg(not(loom))]
fn a_share_whose_panic_payload_panics_on_drop_yields_none_on_the_caller_and_from_a_join() {
    use crate::storage::{Bomb, Dropped};
    let cpus = super::super::CpuSet::current().unwrap();
    let dropped = Dropped::default();
    let bombs = vec![
        Some(Bomb(std::sync::Arc::clone(&dropped))),
        Some(Bomb(std::sync::Arc::clone(&dropped))),
        None,
    ];
    let results = super::spread(
        bombs,
        |k| k == 1,
        &cpus,
        |k, bomb| {
            if let Some(bomb) = bomb {
                std::panic::panic_any(bomb);
            }
            k
        },
    );
    assert_eq!(results, [None, None, Some(2)]);
    assert_eq!(*dropped.lock().unwrap(), ["bomb", "bomb", "fuse"]);
}

/// The control of the payload disposal: with a caught payload dropped bare (`BARE_PAYLOAD`), the destructor's panic
/// unwinds out of `spread`, from the share on the calling thread and from the worker's join alike.
#[test]
#[cfg(not(loom))]
fn a_bare_drop_of_a_panic_payload_that_panics_unwinds_out_of_spread() {
    use crate::storage::{Bomb, Dropped};
    let cpus = super::super::CpuSet::current().unwrap();
    super::BARE_PAYLOAD.with(|bare| bare.set(true));
    let unwound = [false, true].map(|busy| {
        let dropped = Dropped::default();
        let bomb = Bomb(std::sync::Arc::clone(&dropped));
        let spread = std::panic::AssertUnwindSafe(|| {
            super::spread(
                vec![bomb],
                |_| busy,
                &cpus,
                |_, bomb| -> () { std::panic::panic_any(bomb) },
            )
        });
        let unwound = std::panic::catch_unwind(spread).is_err();
        (unwound, dropped.lock().unwrap().clone())
    });
    super::BARE_PAYLOAD.with(|bare| bare.set(false));
    assert_eq!(
        unwound,
        [(true, vec!["bomb", "fuse"]), (true, vec!["bomb", "fuse"])]
    );
}

#[test]
fn a_conversion_stops_at_a_refusal_that_holds_and_reads_on_behind_one_that_drops() {
    use super::super::super::recovery::LoadCause::{Clock, Limit, Saved};
    type Edit = fn(&mut CaptureEntry);
    let two_extents: Edit =
        |entry| (entry.extents).push(super::ExtentLocator::new(4000, 1).unwrap().bits());
    let stepped: Edit = |entry| entry.deadline_ns = u64::MAX / 2;
    let outside: Edit =
        |entry| entry.extents = vec![super::ExtentLocator::new(4096, 1).unwrap().bits()];
    let malformed: Edit = |entry| entry.lifetime_ms = 0;
    let unissued: Edit = |entry| entry.allocation &= !0xFFFF_FFFF;
    let foreign: Edit = |entry| entry.session += 1 << 32;
    let stepped_of_two_extents: Edit = |entry| {
        entry.deadline_ns = u64::MAX / 2;
        (entry.extents).push(super::ExtentLocator::new(4000, 1).unwrap().bits());
    };
    let backward = Some(ClockReason::Other(ClockOther::BackwardStep));
    let unrestorable = LoadRefusal::Unrestorable;
    type Ended = (LoadRefusal, Option<LoadCause>, Option<ClockReason>, usize);
    type Case<'a> = (&'a str, &'a [(usize, Edit)], Ended);
    let cases: [Case<'_>; 11] = [
        (
            "an entry that drops alone",
            &[(0, two_extents)],
            (unrestorable, Some(Limit), None, 2),
        ),
        (
            "a malformed pair behind an entry of two extents",
            &[(0, two_extents), (5, malformed)],
            (unrestorable, Some(Limit), None, 2),
        ),
        (
            "a withheld pair behind an entry of the incarnation 0",
            &[(0, unissued), (1, stepped)],
            (unrestorable, Some(Clock), backward, 1),
        ),
        (
            "a withheld pair behind an entry of a session the writer does not admit",
            &[(0, foreign), (1, stepped)],
            (unrestorable, Some(Clock), backward, 1),
        ),
        (
            "a withheld pair on an entry of two extents",
            &[(0, stepped_of_two_extents)],
            (unrestorable, Some(Clock), backward, 1),
        ),
        (
            "a withheld pair on an entry of two extents behind an entry that drops",
            &[(0, malformed), (5, stepped_of_two_extents)],
            (unrestorable, Some(Clock), backward, 2),
        ),
        (
            "a withheld pair behind an entry that drops",
            &[(0, two_extents), (5, stepped)],
            (unrestorable, Some(Clock), backward, 2),
        ),
        (
            "an extent past the payload behind an entry that drops",
            &[(0, two_extents), (5, outside)],
            (LoadRefusal::Bounds, None, None, 2),
        ),
        (
            "a withheld pair in the first chunk ahead of an entry that drops",
            &[(1, stepped), (5, two_extents)],
            (unrestorable, Some(Clock), backward, 1),
        ),
        (
            "a withheld pair in the first chunk behind an entry that drops",
            &[(0, two_extents), (1, stepped)],
            (unrestorable, Some(Clock), backward, 1),
        ),
        (
            "an extent past the payload in the first chunk",
            &[(1, outside)],
            (LoadRefusal::Bounds, None, None, 1),
        ),
    ];
    let (store, entries, _) = written_in(many, 1);
    relaunch_in(many, &store, &[], whole(&entries), |storage, volume, _| {
        for (name, edits, ended) in cases {
            let prints = (0u64..).map(|n| n.wrapping_mul(SPREAD) | 1);
            let mut held = planted(&entries[0], 8, false, prints);
            for (at, edit) in edits {
                edit(&mut held[*at].0);
            }
            let (converted, _, peak, bytes) = measured(storage, volume, &held);
            let refusal = converted.refusal;
            assert_eq!(
                (
                    refusal,
                    converted.cause,
                    converted.reason,
                    converted.chunks.len()
                ),
                (
                    Some(MetadataOutcome::Unloadable(ended.0)),
                    ended.1,
                    ended.2,
                    ended.3
                ),
                "{name}: the refusal, its cause, its clock reason and the chunks consumed"
            );
            assert!(
                peak <= bytes,
                "{name}: the job peaks at {peak} bytes, past the {bytes} bytes estimated for its load"
            );
        }
        let prints = (0u64..).map(|n| n.wrapping_mul(SPREAD) | 1);
        let held = planted(&entries[0], 8, false, prints);
        let (converted, _, clean, _) = measured(storage, volume, &held);
        assert_eq!(
            (converted.refusal, converted.placed.len()),
            (None, 8),
            "control: the eight entries as planted restore"
        );
        let prints = (0u64..).map(|n| n.wrapping_mul(SPREAD) | 1);
        let mut held = planted(&entries[0], 8, false, prints);
        malformed(&mut held[7].0);
        let (converted, _, twice, _) = measured(storage, volume, &held);
        assert_eq!(converted.cause, Some(Saved), "the last entry drops");
        assert!(
            twice <= clean,
            "a job whose last entry drops converts its piece twice and peaks at {twice} bytes, past the \
             {clean} bytes of one conversion with no refusal"
        );
        let places = converted.placed.len() + converted.late.len();
        let packed: usize = converted.extents.iter().map(Vec::len).sum();
        assert_eq!(
            (places, packed, converted.units, converted.chunks.len()),
            (0, 0, 0, 2),
            "the pass that reads on judges the seven sound entries of both chunks and places none"
        );
    });
}

fn one_job() -> Storage<TestPlatform> {
    storage_with(|volume| {
        volume.recovery.helpers = 1;
        volume.recovery.jobs = 1;
    })
}

#[test]
fn a_piece_that_drops_waits_for_a_piece_still_queued_and_a_hold_there_decides() {
    let (store, entries, _) = written(2);
    let mut load = entries.clone();
    load[0].deadline_ns = u64::MAX / 2;
    load[1].lifetime_ms = 0;
    relaunch_in(
        one_job,
        &store,
        &[],
        |storage, _| {
            let mut shards: Vec<Vec<Chunk>> = vec![Vec::new(); DESTINATIONS];
            for (destination, held) in printed(storage, &load).into_iter().enumerate() {
                shards[destination].push(Chunk::holding(&[held]));
            }
            SlotLoad::handed(shards)
        },
        |storage, volume, control| {
            let before = pristine(storage);
            let mut waited = None;
            for _ in 0..64 {
                if !volume.readiness().initializing() {
                    break;
                }
                let kept = (volume.metadata.warm.as_ref())
                    .filter(|warm| warm.deferred.is_some())
                    .map(|warm| (warm.deferred, warm.queued.len(), warm.converting));
                waited = waited.or(kept);
                tick(volume, control);
            }
            let dropped = (LoadRefusal::Unrestorable, Some(LoadCause::Saved));
            assert_eq!(
                waited,
                Some((Some(dropped), 1, 0)),
                "premise: the malformed piece landed and was kept while the piece of the withheld pair \
                 stood queued and no piece was out"
            );
            let outcome = MetadataOutcome::Unloadable(LoadRefusal::Unrestorable);
            refused(storage, volume, control, (outcome, before));
            let warm = volume.recovery_record().warm;
            assert_eq!(
                (warm.cause, warm.reason),
                (
                    Some(LoadCause::Clock),
                    Some(ClockReason::Other(ClockOther::BackwardStep))
                ),
                "the piece dispatched behind the kept refusal holds the load"
            );
        },
    );
}

#[test]
fn a_piece_that_holds_decides_a_load_whichever_of_its_pieces_lands_first() {
    use super::super::super::recovery::LoadCause::{Clock, Limit, Saved};
    use super::super::report::RecoveryPhase;
    type Edit = fn(&mut CaptureEntry);
    let sound: Edit = |_| {};
    let malformed: Edit = |entry| entry.lifetime_ms = 0;
    let two_extents: Edit = |entry| entry.extents.push(entry.extents[0]);
    let stepped: Edit = |entry| entry.deadline_ns = u64::MAX / 2;
    let long_tail: Edit = |entry| entry.tail = super::IO_UNIT as u16;
    let backward = Some(ClockReason::Other(ClockOther::BackwardStep));
    let unrestorable = LoadRefusal::Unrestorable;
    type Ended = (LoadRefusal, Option<LoadCause>, Option<ClockReason>);
    type Case = (&'static str, [Edit; 2], Ended, (u64, usize));
    let cases: [Case; 7] = [
        (
            "a withheld pair lands ahead of a malformed pair",
            [malformed, stepped],
            (unrestorable, Some(Clock), backward),
            (2, 2),
        ),
        (
            "a withheld pair lands behind a malformed pair",
            [stepped, malformed],
            (unrestorable, Some(Clock), backward),
            (3, 1),
        ),
        (
            "a tail of a whole unit lands behind a malformed pair",
            [long_tail, malformed],
            (LoadRefusal::Bounds, None, None),
            (3, 1),
        ),
        (
            "a malformed pair lands ahead of a sound entry",
            [sound, malformed],
            (unrestorable, Some(Saved), None),
            (3, 0),
        ),
        (
            "a malformed pair lands behind a sound entry",
            [malformed, sound],
            (unrestorable, Some(Saved), None),
            (3, 0),
        ),
        (
            "two extents land ahead of a malformed pair",
            [malformed, two_extents],
            (unrestorable, Some(Limit), None),
            (3, 0),
        ),
        (
            "two extents land behind a malformed pair",
            [two_extents, malformed],
            (unrestorable, Some(Saved), None),
            (3, 0),
        ),
    ];
    let (store, entries, _) = written(2);
    for (name, edits, ended, (adopted, out)) in cases {
        let mut load = entries.clone();
        for (entry, edit) in load.iter_mut().zip(edits) {
            edit(entry);
        }
        relaunch(
            &store,
            |storage, _| {
                let mut shards: Vec<Vec<Chunk>> = vec![Vec::new(); DESTINATIONS];
                for (destination, held) in printed(storage, &load).into_iter().enumerate() {
                    shards[destination].push(Chunk::holding(&[held]));
                }
                SlotLoad::handed(shards)
            },
            |storage, volume, control| {
                let before = pristine(storage);
                settle(volume, control);
                let outcome = MetadataOutcome::Unloadable(ended.0);
                refused(storage, volume, control, (outcome, before));
                let recovery = volume.recovery_record();
                assert_eq!(
                    (recovery.warm.cause, recovery.warm.reason),
                    (ended.1, ended.2),
                    "{name}"
                );
                let warm = volume.metadata.warm.as_ref().expect("a staged load");
                assert_eq!(
                    (
                        recovery.phase(RecoveryPhase::Adoption).operations,
                        warm.converting as usize
                    ),
                    (adopted, out),
                    "{name}: the terminals adopted, of three pieces, and the pieces not folded at the end"
                );
            },
        );
    }
}

/// A destination of 2,049 entries that descend by slot and whose fingerprints share one publication group holds every
/// per-entry term of the estimate at once: the ascending run's room, the late reservation, the packed extents, the
/// publication pairs and a probe table of four words an entry. The peak of its conversion and collision check stays
/// within [`warm_bytes`](super::warm_bytes) and within one place an entry of it.
#[test]
fn a_conversion_of_late_entries_in_one_group_peaks_within_one_place_an_entry_of_the_estimate() {
    let (store, entries, _) = written_in(many, 1);
    relaunch_in(many, &store, &[], whole(&entries), |storage, volume, _| {
        let index = storage.index().unwrap();
        let offsets = super::groups_of(&index.geometry).0;
        let first = |print: &u64| {
            let route = index.hasher.reroute_unpaid(*print, &index.geometry);
            route.is_some_and(|route| {
                offsets[route.position()] + (route.bucket() >> super::RUN_BITS) == 0
            })
        };
        let prints = (1u64..).map(|n| n.wrapping_mul(SPREAD) | 1).filter(first);
        let held = planted(&entries[0], 2049, true, prints);
        let (converted, _, peak, bytes) = measured(storage, volume, &held);
        assert_eq!(converted.refusal, None);
        let places = (converted.placed.len(), converted.late.capacity());
        assert_eq!(places, (1, 2048));
        assert!(peak <= bytes, "peak {peak} of {bytes} estimated bytes");
        // The estimate holds the lanes' lists by part beside these terms, which the installs behind them take.
        let lists = split(storage).0 * super::PARTS * size_of::<super::Links>();
        assert!(
            peak > bytes - lists - 2049 * size_of::<super::Placed>(),
            "peak {peak} of {bytes} estimated bytes"
        );
    });
}

/// A capture pass refuses to start while the attach gate runs and while the warm load runs, so no pass can take a
/// `t0` below the restored slots' insertion steps; the install ticks and the commit each advance the capture epoch;
/// after the commit a pass starts and drains every restored entry.
#[test]
fn a_capture_start_during_the_warm_load_refuses_and_the_first_after_names_every_entry() {
    use super::super::super::recovery::CaptureError;
    let (store, entries, _) = written(3);
    relaunch(&store, whole(&entries), |storage, volume, control| {
        assert_eq!(
            storage.readiness.state_and_attach_gate(),
            (State::Detached, true)
        );
        assert_eq!(
            storage.start_capture(1024, true, 1024).err(),
            Some(CaptureError::Unavailable),
            "the attach gate runs"
        );
        let mut epochs = Vec::new();
        for at in [Stage::Convert, Stage::Install, Stage::Publish] {
            reach(volume, control, at);
            assert_eq!(
                storage.start_capture(1024, true, 1024).err(),
                Some(CaptureError::Unavailable),
                "{at:?}"
            );
            epochs.push(storage.capture_epoch().0);
        }
        settle(volume, control);
        epochs.push(storage.capture_epoch().0);
        assert!(
            epochs[0] == epochs[1] && epochs[1] < epochs[2] && epochs[2] < epochs[3],
            "the install ticks and the commit advance the epoch: {epochs:?}"
        );
        storage.start_capture(1024, true, 1024).unwrap();
        assert_eq!(drain(storage).len(), entries.len());
    });
}

/// A withdrawal the tick observes while a warm attempt loads cancels the attempt's helpers, so the pool's threads end
/// while the withdrawn volume lives on, and the media keep the predecessor's bytes.
#[test]
#[cfg(not(loom))]
fn a_withdrawal_during_a_warm_load_ends_the_helpers() {
    let (store, entries, _) = written(3);
    let before = store.borrow().clone();
    let storage = narrow();
    let buffers = arena_with(4, 9);
    let (mut volume, control) = attach_over(&storage, &buffers, &store).unwrap();
    let load = decoded(&storage, &entries, volume.authority.session().get(), false);
    volume.assume_warm(load, fenced(&[])).unwrap();
    PARK.with(|park| park.set(true));
    reach(&mut volume, &control, Stage::Convert);
    PARK.with(|park| park.set(false));
    assert!(
        volume.metadata.helpers.is_some(),
        "the warm attempt started its pool"
    );
    let ended = |volume: &TestVolume<'_, '_>| {
        (volume.metadata.helpers.as_ref()).is_some_and(super::super::helpers::Helpers::ended)
    };
    assert!(
        !ended(&volume),
        "the helper threads run until the withdrawal"
    );
    assert_eq!(storage.withdraw(), State::Withheld);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline && !ended(&volume) {
        tick(&mut volume, &control);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        ended(&volume),
        "the withdrawn attempt's helper threads ended"
    );
    assert_eq!(
        resident(&storage),
        0,
        "the withdrawn attempt installed nothing"
    );
    assert!(*store.borrow() == before, "the media is unchanged");
}

/// A CPU set the kernel refuses for the helpers fails the warm attempt's pool start: the attempt ends
/// `MetadataFailed` with no pool, no restored entry and the media unchanged.
#[test]
#[cfg(not(loom))]
fn a_refused_helper_placement_ends_the_warm_attempt_with_no_write() {
    let (store, entries, _) = written(3);
    let before = store.borrow().clone();
    let allowed = super::super::CpuSet::current().unwrap();
    let outside = (0..super::super::MAX_CPUS)
        .rev()
        .find(|&cpu| !allowed.contains(cpu))
        .expect("some CPU index lies outside the allowed set");
    let storage = storage_with(|volume| {
        volume.recovery.cpus = super::super::CpuSet::from_cpus(&[outside]).unwrap();
    });
    let buffers = arena_with(4, 9);
    let (mut volume, control) = attach_over(&storage, &buffers, &store).unwrap();
    let load = decoded(&storage, &entries, volume.authority.session().get(), false);
    volume.assume_warm(load, fenced(&[])).unwrap();
    for _ in 0..64 {
        tick(&mut volume, &control);
    }
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::MetadataFailed);
    assert!(volume.metadata.helpers.is_none(), "no pool started");
    assert_eq!(
        resident(&storage),
        0,
        "the failed attempt installed nothing"
    );
    drop(volume);
    assert!(*store.borrow() == before, "the media is unchanged");
}

/// ENDED-HOLDS: a warm attempt withdrawn at its publication leaves its installed, unpublished slots anchored, so after
/// the volume quiesces and releases, the storage's finalization reports them blocked and releases no extent.
#[test]
fn a_storage_after_an_ended_warm_attempt_finalizes_blocked() {
    use super::super::super::publication_tests::drain;
    use super::super::super::test_platform::blocked;
    let (store, entries, _) = written(3);
    let mut storage = narrow();
    let buffers = arena_with(4, 9);
    {
        let (mut volume, control) = attach_over(&storage, &buffers, &store).unwrap();
        let load = decoded(&storage, &entries, volume.authority.session().get(), false);
        volume.assume_warm(load, fenced(&[])).unwrap();
        PARK.with(|park| park.set(true));
        reach(&mut volume, &control, Stage::Publish);
        PARK.with(|park| park.set(false));
        assert_eq!(resident(&storage), entries.len());
        let held = units(&storage);
        assert_eq!(storage.withdraw(), State::Withheld);
        let mut out = Vec::with_capacity(16);
        for _ in 0..64 {
            if matches!(
                volume.close(),
                super::super::super::QuiesceProgress::Quiesced(_)
            ) {
                break;
            }
            control.tick(64);
            let _ = volume.poll_storage(0, &mut out);
            out.clear();
        }
        assert!(volume.release().is_ok());
        assert_eq!(units(&storage), held, "the ended attempt frees no extent");
        storage.close();
        drain(&storage);
    }
    assert_eq!(
        blocked(&mut storage),
        super::super::super::Blockers {
            held_slots: entries.len(),
            ..Default::default()
        }
    );
}

/// A pool that already carries an object when the hold runs, here a fill reserved before the attach, refuses the
/// allocator's rebuild: the attempt ends `MetadataFailed` with the units the reservation left and no device command;
/// and a pool gate poisoned at the hold, the install or the commit ends the attempt `MetadataFailed` there.
#[test]
fn a_hold_over_a_used_pool_or_a_poisoned_gate_fails_the_attempt() {
    let (store, entries, _) = written(3);
    let storage = narrow();
    let mut budget = super::super::super::budget::WorkBudget::new(1 << 20);
    let reserved = storage.reserve(Some(0), Some(100), &mut budget).unwrap();
    let buffers = arena_with(4, 9);
    let (mut volume, control) = attach_over(&storage, &buffers, &store).unwrap();
    let load = decoded(&storage, &entries, volume.authority.session().get(), false);
    volume.assume_warm(load, fenced(&[])).unwrap();
    PARK.with(|park| park.set(true));
    reach(&mut volume, &control, Stage::Hold);
    let before = units(&storage);
    tick(&mut volume, &control);
    PARK.with(|park| park.set(false));
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::MetadataFailed);
    assert_eq!(units(&storage), before);
    assert_eq!(
        past_the_root_gate(&volume, &control),
        0,
        "no device command past the root gate"
    );
    drop(reserved);
    for at in [Stage::Hold, Stage::Install, Stage::Commit] {
        relaunch(&store, whole(&entries), |storage, volume, control| {
            reach(volume, control, at);
            storage
                .live_pool()
                .unwrap()
                .try_lock_quiet()
                .unwrap()
                .poison();
            volume.warm_step();
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::MetadataFailed,
                "{at:?}"
            );
            assert_ne!(volume.readiness(), State::Loaded, "{at:?}");
        });
    }
}

/// A destination split into many conversion pieces holds one set of lane vectors per piece, and over 64 lanes those
/// vectors outweigh the load's entries: converting every piece of a 128-chunk destination and keeping every result
/// allocates at most [`warm_bytes`](super::warm_bytes), which charges each piece [`pieces`](super::pieces) adds.
#[test]
fn every_conversion_piece_s_vectors_fit_the_warm_bytes_estimate() {
    let (store, entries, _) = written_in(many, 1);
    relaunch_in(many, &store, &[], whole(&entries), |storage, volume, _| {
        let lanes = 64;
        let chunks: Vec<Chunk> = (0..128u64)
            .map(|n| {
                let mut entry = entries[0].clone();
                entry.key[..8].copy_from_slice(&n.to_le_bytes());
                entry.allocation = n << 32 | 1;
                entry.extents = vec![super::ExtentLocator::new(2 * n, 1).unwrap().bits()];
                Chunk::holding(&[(entry, n.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)])
            })
            .collect();
        let (slots, payload_units): (usize, u64) = (4096, 4096);
        let load = SlotLoad::handed(vec![chunks.clone()]);
        let index = storage.index().unwrap();
        let groups = super::groups_of(&index.geometry);
        let coverage = fenced(&[]);
        let bytes = super::warm_bytes(&load, payload_units, (lanes, &index.geometry), 0).unwrap();
        let pieces = super::pieces(vec![chunks], lanes);
        assert_eq!(
            pieces.len(),
            2 * lanes,
            "one destination splits into 2 * lanes pieces"
        );
        let routing = (index.hasher.clone(), index.geometry.clone());
        let split = super::Split {
            lane: slots.div_ceil(lanes),
            band: (payload_units.div_ceil(64) as usize).div_ceil(lanes),
            lanes,
            payload_units,
            slots,
        };
        let live = crate::instrument::live_bytes();
        crate::instrument::reset_peak();
        let mut converted = Vec::with_capacity(pieces.len());
        for (destination, chunks) in pieces {
            converted.push(super::convert::<false>(super::Convert {
                destination,
                chunks,
                split,
                coverage: std::sync::Arc::clone(&coverage),
                contracts: (storage.clock.encode(), storage.clock),
                sample: volume.recovery_sample(),
                record: storage.record,
                max_units: u64::from(volume.max_units),
                tail_bound: 0,
                places: None,
                writer: volume.authority.session().get(),
            }));
        }
        let (_, collided) = grouped(&converted, (&routing, &groups), 0);
        let peak = crate::instrument::peak_bytes().wrapping_sub(live);
        assert!(!collided);
        assert!(converted.iter().all(|piece| piece.refusal.is_none()));
        assert!(peak <= bytes, "peak {peak} of {bytes} estimated bytes");
    });
}

#[test]
fn the_chunk_lists_of_a_load_of_many_full_units_fit_their_term_of_the_warm_estimate() {
    use super::super::super::recovery::checkpoint::encode;
    use super::super::super::recovery::checkpoint_tests::{Fed, SESSION, checkpoint};
    let (store, entries, _) = written_in(many, 1);
    relaunch_in(many, &store, &[], whole(&entries), |storage, volume, _| {
        let (data_units, lanes) = (256, 4);
        let count = data_units * crate::failover::records::UNIT_ENTRIES as usize;
        let full: Vec<CaptureEntry> = (0..count as u64)
            .map(|n| {
                let mut entry = entries[0].clone();
                entry.key[..8].copy_from_slice(&n.to_le_bytes());
                (entry.allocation, entry.session) = (n << 32 | 1, SESSION);
                entry.extents = vec![super::ExtentLocator::new(n, 1).unwrap().bits()];
                entry
            })
            .collect();
        let limits = LoadLimits {
            payload_end: count as u64,
            slot_count: count,
            n_max: count,
            ..limits(storage)
        };
        let units = encode(Crc32c::detect(), checkpoint(5), &full, u32::MAX).unwrap();
        assert_eq!(units.len(), data_units + 1, "every data unit is full");
        let mut fed = Fed::under(units.len(), limits, DESTINATIONS);
        for (at, unit) in units.iter().enumerate() {
            fed.land(at, &unit[..]);
        }
        let load = fed.finish();
        assert_eq!((load.verdict, &load.damage), (Ok(()), &None));
        let chunks: usize = load.shards.iter().map(Vec::len).sum();
        assert_eq!(
            chunks,
            DESTINATIONS * data_units,
            "one chunk for each unit at each destination"
        );
        let groups = super::groups_of(&storage.index().unwrap().geometry).1;
        let estimate = |chunks: usize| {
            let load = (count, chunks, DESTINATIONS);
            super::warm_estimate(load, count as u64, (lanes, groups, 0), 0).unwrap()
        };
        let term = estimate(chunks) - estimate(0);
        let decoded: usize = load.shards.iter().map(Vec::capacity).sum();
        let pieces = super::pieces(load.shards, lanes);
        let held: usize = pieces.iter().map(|(_, chunks)| chunks.capacity()).sum();
        let split = held - decoded;
        let coverage = std::sync::Arc::new(fenced(&[]));
        let mut consumed = 0;
        for (destination, chunks) in pieces {
            let converted = super::convert::<false>(super::Convert {
                destination,
                chunks,
                split: super::Split {
                    lane: count.div_ceil(lanes),
                    band: count.div_ceil(64).div_ceil(lanes),
                    lanes,
                    payload_units: count as u64,
                    slots: count,
                },
                coverage: std::sync::Arc::clone(&coverage),
                contracts: (storage.clock.encode(), storage.clock),
                sample: volume.recovery_sample(),
                record: storage.record,
                max_units: u64::from(volume.max_units),
                tail_bound: 0,
                places: None,
                writer: SESSION,
            });
            assert!(converted.refusal.is_none(), "{:?}", converted.refusal);
            consumed += converted.chunks.capacity();
        }
        let lists = (split + consumed) * size_of::<Chunk>();
        assert!(
            split > 0 && consumed == chunks && lists <= term,
            "the pieces' {split} split-off handles and the conversions' {consumed} consumed handles hold {lists} bytes beside the {term} the estimate adds for the load's chunks"
        );
    });
}

/// A capture pass started before the attach, while readiness reads `Detached`, takes a `t0` below every restored
/// slot's insertion step; the warm install abandons it, so it can publish no cut that omits the restored entries, and
/// the first pass after the commit names every entry.
#[test]
fn a_capture_pass_started_before_the_attach_is_abandoned_by_the_install() {
    let (store, entries, _) = written(3);
    let storage = narrow();
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    let buffers = arena_with(4, 9);
    let (mut volume, control) = attach_over(&storage, &buffers, &store).unwrap();
    let load = decoded(&storage, &entries, volume.authority.session().get(), false);
    volume.assume_warm(load, fenced(&[])).unwrap();
    PARK.with(|park| park.set(true));
    settle(&mut volume, &control);
    PARK.with(|park| park.set(false));
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    assert_eq!(
        storage.capture_next(counter).err(),
        Some(super::super::super::recovery::CaptureError::Abandoned)
    );
    storage.pool().capture_lock().unwrap().finish();
    storage.start_capture(1024, true, 1024).unwrap();
    assert_eq!(drain(&storage).len(), entries.len());
}

/// A capture proof taken before the attach, over the empty pool, refuses `Replaced` at its Publish after the warm
/// commit, with no checkpoint named, so it cannot replace the restored set with the pre-attach membership; a pass
/// started before the attach and proven after it refuses `Replaced` at its proof; and a proof taken after the commit,
/// under the current epoch, publishes a checkpoint of every restored entry.
#[test]
fn a_proof_minted_before_the_warm_commit_refuses_at_publish_and_one_after_publishes() {
    use super::super::super::checkpoint::WriteRefused;
    use super::super::super::checkpoint::tests::{SESSION, published_capture};
    use super::super::super::recovery::CaptureError;
    let (store, entries, _) = written(3);
    let storage = narrow();
    let tenure = (shard(), SESSION);
    let before = storage.start_capture(1024, true, 1024).unwrap();
    assert_eq!(drain(&storage), Vec::new());
    let bound = super::super::super::volume_fixture::prefix_layout(&storage);
    storage.set_attached_layout(bound).unwrap();
    (storage.set_block_write(super::super::super::device::BlockWrite::Atomic))
        .expect("premise: words stored by hand, so that a proof leaves ahead of the attach");
    let early = storage.cut_intact(tenure, before).unwrap();
    storage.pool().capture_lock().unwrap().finish();
    let spanning = storage.start_capture(1024, true, 1024).unwrap();
    assert_eq!(drain(&storage), Vec::new());
    let buffers = arena_with(4, 9);
    let (mut volume, control) = attach_over(&storage, &buffers, &store).unwrap();
    let load = decoded(&storage, &entries, volume.authority.session().get(), false);
    volume.assume_warm(load, fenced(&[])).unwrap();
    PARK.with(|park| park.set(true));
    reach(&mut volume, &control, Stage::Convert);
    assert_eq!(
        storage.cut_intact(tenure, spanning),
        Err(CaptureError::Replaced),
        "a pass from before the attach proves nothing after it"
    );
    settle(&mut volume, &control);
    PARK.with(|park| park.set(false));
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    assert_eq!(
        published_capture(&[], (&early, storage.capture_epoch())),
        (Err(WriteRefused::Replaced), None),
        "a proof of the pre-attach membership publishes nothing"
    );
    storage.pool().capture_lock().unwrap().finish();
    let after = storage.start_capture(1024, true, 1024).unwrap();
    let captured = drain(&storage);
    assert_eq!(captured.len(), entries.len());
    let proof = storage.cut_intact(tenure, after).unwrap();
    let (published, named) = published_capture(&captured, (&proof, storage.capture_epoch()));
    assert_eq!(published, Ok(()));
    assert_eq!(named.map(|ck| ck.capture), Some(after));
}

/// A record of version 0 is judged by its key as FILL admission judges it: coverage over an
/// interval that excludes 0 still omits the entry, its units free, and the other entry serves.
#[test]
fn a_version_zero_entry_under_any_interval_of_its_key_is_omitted() {
    let (store, entries, writer) = written(2);
    relaunch_under(
        narrow,
        &store,
        fenced_over(&[entries[0].key], (5, 9)),
        whole(&entries),
        |storage, volume, control| {
            settle(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            let warm = volume.metadata.warm.as_ref().unwrap();
            assert_eq!((warm.rows(), warm.omitted), (1, 1));
            assert_eq!(
                (units(storage).0, first_publish(storage, volume)),
                (writer.0, 1),
                "the omitted entry keeps its units until the first Publish returns them"
            );
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            assert!(matches!(
                lookup(&mut reader, &entries[0].key, 4),
                Err(LookupError::Missing)
            ));
            let n = entries[1].key[0];
            assert_eq!(
                served(storage, volume, control, n),
                [&key(n)[..4], &[n; 40][..]].concat()
            );
        },
    );
}

/// The page count of the coverage that the saturated-page cases hand a load. Of its four pages, page 2 holds key 1
/// with keys 5 and 9, and page 0 holds key 2 with keys 7 and 12; the cases leave pages 1 and 3 empty.
const PAGES: std::num::NonZeroU16 = std::num::NonZeroU16::new(4).unwrap();

/// The page of [`PAGES`] that holds key 1, and the keys of it whose invalidations saturate it.
const ONE: (u16, [u8; 2]) = (2, [5, 9]);

/// The page of [`PAGES`] that holds key 2, and the keys of it whose invalidations saturate it.
const TWO: (u16, [u8; 2]) = (0, [7, 12]);

/// The values of the four pages, where the page of key 2 holds `two` and the page of key 1 holds `one`.
fn paged(two: CoveragePage, one: CoveragePage) -> [CoveragePage; 4] {
    [two, CoveragePage::default(), one, CoveragePage::default()]
}

/// What a load showed for one captured key: the key, and the bytes a read of it delivered at `Live` or `None` where
/// the key read missing.
type Shown = ([u8; 32], Option<Vec<u8>>);

/// What a load counted: the entries it installed, omitted and judged expired, by its recovery report, and the units it
/// left free beyond the writer's.
#[derive(Debug, PartialEq)]
struct Counts {
    installed: u64,
    omitted: u64,
    expired: u64,
    freed: u64,
}

/// The values of a coverage page of [`PAGES`] before and after its saturation, built by the merge function under
/// a cap of one entry from the entries that two invalidations at version 0 would write: that of `key(held)`, then
/// that of `key(over)`, which would pass the cap. Asserts as premises that both keys lie on `page`, that the first
/// value holds its one entry and reads unsaturated, and that the second reads saturated and holds none, since a fence
/// refuses a page that reads saturated beside an entry.
fn saturating((page, [held, over]): (u16, [u8; 2])) -> (CoveragePage, CoveragePage) {
    use super::super::super::cache::coverage::{
        Interval, Limits, decode_entries, merged, page_len, page_of,
    };
    let limits = Limits {
        intervals: 4,
        page_bytes: page_len(1),
    };
    let zero = super::super::super::CacheVersion(0);
    let entry = |n: u8| (key(n), Interval::new(zero, zero).unwrap());
    assert_eq!([held, over].map(|n| page_of(&key(n), PAGES)), [page; 2]);
    let before = merged(&CoveragePage::default(), entry(held), limits).unwrap();
    let after = merged(&before, entry(over), limits).unwrap();
    assert_eq!(decode_entries(&before.entries), Some(vec![entry(held)]));
    assert_eq!((before.saturated, after.saturated), (false, true));
    assert!(after.entries.is_empty(), "a saturated page holds no entry");
    (before, after)
}

/// The bytes [`written`] and [`written_with_key_one_at`] publish under each of their two keys, as a read delivers
/// them.
fn published() -> [([u8; 32], Vec<u8>); 2] {
    [1, 2].map(|n| (key(n), payload(&key(n), &[n; 40])))
}

/// [`loaded_from`] on a relaunch of [`narrow`] for the entries [`written`] captured, each at version 0.
fn loaded_under(pages: &[CoveragePage; 4]) -> (Counts, Vec<Shown>) {
    loaded_from(narrow, written(2), 0, pages)
}

/// [`loaded_on`] for the two entries a writer captured, handed with its media and its units as [`written`] returns
/// them. Asserts as premises that keys 1 and 2 lie on pages 2 and 0 and that the captured entry of key 1 stands at
/// version `first` and that of key 2 at version 0.
fn loaded_from(
    make: fn() -> Storage<TestPlatform>,
    (store, entries, writer): (Media, Vec<CaptureEntry>, (u64, u64)),
    first: u64,
    pages: &[CoveragePage; 4],
) -> (Counts, Vec<Shown>) {
    use super::super::super::cache::coverage::page_of;
    assert_eq!([1, 2].map(|n| page_of(&key(n), PAGES)), [ONE.0, TWO.0]);
    let mut captured: Vec<_> = (entries.iter())
        .map(|entry| (entry.key, entry.version))
        .collect();
    captured.sort();
    assert_eq!(captured, [(key(1), first), (key(2), 0)]);
    loaded_on(make, (store, entries, writer), pages)
}

/// Runs a warm load of the entries a writer captured, handed with its media and its units as [`written`] returns
/// them, on a relaunch of `make` under the coverage of `pages`, the values of the pages in page order, to `Live`.
/// Asserts that the load ends open and that its recovery report holds the warm attempt's own installed and omitted
/// counts. Returns what the load counted and what a read of each captured key showed, in key order.
fn loaded_on(
    make: fn() -> Storage<TestPlatform>,
    (store, entries, writer): (Media, Vec<CaptureEntry>, (u64, u64)),
    pages: &[CoveragePage; 4],
) -> (Counts, Vec<Shown>) {
    use super::super::super::cache::coverage::Coverage;
    relaunch_under(
        make,
        &store,
        std::sync::Arc::new(Coverage::of_pages(PAGES, pages)),
        whole(&entries),
        |storage, volume, control| {
            settle(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            let warm = volume.metadata.warm.as_ref().unwrap();
            let report = volume.recovery_report().warm;
            assert_eq!(
                (report.installed, report.omitted),
                (warm.rows(), warm.omitted)
            );
            assert_eq!(
                units(storage).0,
                writer.0,
                "the omitted entries keep their units ahead of the first Publish"
            );
            let counts = Counts {
                installed: report.installed,
                omitted: report.omitted,
                expired: report.expired,
                freed: first_publish(storage, volume),
            };
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            let mut shown: Vec<Shown> = (entries.iter())
                .map(|entry| {
                    let read = read_or_miss(&mut reader, volume, control, &entry.key);
                    (entry.key, read)
                })
                .collect();
            shown.sort();
            (counts, shown)
        },
    )
}

/// The rule that what a load showed breaks against a reference: `pages`, the values of the coverage pages in page
/// order, and `published`, the bytes the writer published under each captured key, in the key order of `shown`. The
/// judge reads a key's page with `page_of` and a value's `saturated` flag and entries, and never the coverage's own
/// exclusion rule. A key on a saturated page must read missing. The reference holds the coverage alone, so the judge
/// takes each captured key for an entry that the load restores unless its coverage excludes it, neither live-only
/// nor expired, as both entries of [`written`] are: nothing excludes such a key whose page is not saturated and
/// holds no entry of the key, so the load must serve it its published bytes. The judge rules on no captured key that
/// an entry of an unsaturated page names: the coverage excludes such a key at version 0 under any interval and at a
/// later version under an interval that contains it, and the reference holds no captured version. It asserts that
/// the reference names no such key, and that `shown` holds each captured key once, in the order of `published`.
fn judged(
    shown: &[Shown],
    pages: &[CoveragePage; 4],
    published: &[([u8; 32], Vec<u8>)],
) -> Result<(), &'static str> {
    use super::super::super::cache::coverage::{decode_entries, page_of};
    assert!(
        (shown.iter().map(|(key, _)| key)).eq(published.iter().map(|(key, _)| key)),
        "what the load showed holds each captured key once, in the order of the published bytes"
    );
    for ((key, bytes), (_, exact)) in shown.iter().zip(published) {
        let value = &pages[usize::from(page_of(key, PAGES))];
        let entries = decode_entries(&value.entries).expect("a reference value's entries decode");
        assert!(
            value.saturated || entries.iter().all(|(of, _)| of != key),
            "the judge rules on no captured key that an entry of an unsaturated page names"
        );
        if value.saturated && bytes.is_some() {
            return Err("a captured key on a saturated page is served");
        }
        if !value.saturated && bytes.as_ref() != Some(exact) {
            return Err("a captured key that nothing excludes is missing or is served other bytes");
        }
    }
    Ok(())
}

/// A warm load that is handed a coverage with a saturated page omits the captured entry whose key lies on that page,
/// though no invalidation named the key, counts it once and serves the other entry: under the empty page of key 2
/// and the saturated page of key 1 the load ends open with one entry installed, one omitted and one unit more free
/// than the writer left, key 1 reads missing, key 2 is served its exact published bytes, and the judge accepts the
/// load against the page values and the published bytes. Held to published bytes that differ from key 2's in any one
/// byte, the same load fails by the judge's second rule: the key that nothing excludes is then served other bytes.
#[test]
fn a_load_handed_a_saturated_coverage_page_omits_its_member_and_serves_the_other_entry() {
    let (_, saturated) = saturating(ONE);
    let pages = paged(CoveragePage::default(), saturated);
    let [_, (_, two)] = published();
    let (counts, shown) = loaded_under(&pages);
    assert_eq!((counts.installed, counts.omitted, counts.freed), (1, 1, 1));
    assert_eq!(shown, [(key(1), None), (key(2), Some(two.clone()))]);
    assert_eq!(judged(&shown, &pages, &published()), Ok(()));
    for at in 0..two.len() {
        let mut other = published();
        other[1].1[at] ^= 1;
        assert_eq!(
            judged(&shown, &pages, &other),
            Err("a captured key that nothing excludes is missing or is served other bytes"),
            "held to published bytes of key 2 that differ in byte {at}"
        );
    }
}

/// Control: the judge fails a load that serves a member of a saturated page. Under the page of key 1 as it stood
/// before the saturating invalidation, one entry and no saturation, the load omits nothing and serves both keys
/// their exact bytes, which the judge accepts against the page values the load was handed; held to the saturated
/// value of that page, that load fails by the judge's first rule, against the published bytes and against published
/// bytes of key 1 that differ from the served ones.
#[test]
fn a_served_member_of_a_saturated_page_fails_the_judge_of_the_page_values() {
    let (before, saturated) = saturating(ONE);
    let handed = paged(CoveragePage::default(), before);
    let (counts, shown) = loaded_under(&handed);
    let counted = (counts.installed, counts.omitted, counts.freed);
    assert_eq!(counted, (2, 0, 0), "premise: nothing is omitted");
    let served = published().map(|(key, bytes)| (key, Some(bytes)));
    assert_eq!(shown, served, "premise: key 1 is served its exact bytes");
    assert_eq!(judged(&shown, &handed, &published()), Ok(()));
    let saturated = paged(CoveragePage::default(), saturated);
    assert_eq!(
        judged(&shown, &saturated, &published()),
        Err("a captured key on a saturated page is served")
    );
    let mut other = published();
    other[0].1[0] ^= 1;
    assert_eq!(
        judged(&shown, &saturated, &other),
        Err("a captured key on a saturated page is served"),
        "whatever bytes the key is served"
    );
}

/// Control: the judge fails a load that omits an entry nothing excludes. Under a coverage in which the page of key
/// 2 is saturated too, the load omits both entries and key 2 reads missing, which the judge accepts against the page
/// values the load was handed; held to a reference in which the page of key 1 alone is saturated, whether the page
/// of key 2 is empty or holds the one entry of key 7 that it held before its saturating invalidation, that load
/// fails by the judge's second rule.
#[test]
fn an_omitted_entry_that_nothing_excludes_fails_the_judge_of_the_page_values() {
    let (before, zero) = saturating(TWO);
    let (_, one) = saturating(ONE);
    let handed = paged(zero, one.clone());
    let (counts, shown) = loaded_under(&handed);
    let counted = (counts.installed, counts.omitted, counts.freed);
    assert_eq!(counted, (0, 2, 2), "premise: both entries are omitted");
    assert_eq!(
        shown,
        [(key(1), None), (key(2), None)],
        "premise: key 2 reads missing"
    );
    assert_eq!(judged(&shown, &handed, &published()), Ok(()));
    for unsaturated in [CoveragePage::default(), before] {
        let reference = paged(unsaturated, one.clone());
        assert_eq!(
            judged(&shown, &reference, &published()),
            Err("a captured key that nothing excludes is missing or is served other bytes"),
            "held to {reference:?}"
        );
    }
}

/// The version at which the later-version cases begin the fill of key 1.
const LATER: u64 = 5;

/// A warm load that is handed a coverage with a saturated page omits the member of that page at a later version as it
/// omits one at version 0: with the fill of key 1 begun at version [`LATER`], under the empty page of key 2 and the
/// saturated page of key 1 the load ends open with one entry installed, one omitted and one unit more free than the
/// writer left, key 1 reads missing, key 2 is served its exact published bytes, and the judge accepts the load
/// against the page values and the published bytes.
#[test]
fn a_load_handed_a_saturated_coverage_page_omits_its_member_at_a_later_version() {
    let (_, saturated) = saturating(ONE);
    let pages = paged(CoveragePage::default(), saturated);
    let [_, (_, two)] = published();
    let (counts, shown) = loaded_from(narrow, written_with_key_one_at(LATER), LATER, &pages);
    assert_eq!((counts.installed, counts.omitted, counts.freed), (1, 1, 1));
    assert_eq!(shown, [(key(1), None), (key(2), Some(two))]);
    assert_eq!(judged(&shown, &pages, &published()), Ok(()));
}

/// Control: the judge fails a load that serves a member of a saturated page at a later version. With the fill of key
/// 1 begun at version [`LATER`], under the page of key 1 as it stood before the saturating invalidation the load
/// omits nothing and serves both keys their exact bytes, which the judge accepts against the page values the load
/// was handed; held to the saturated value of that page, that load fails by the judge's first rule.
#[test]
fn a_served_member_of_a_saturated_page_at_a_later_version_fails_the_judge_of_the_page_values() {
    let (before, saturated) = saturating(ONE);
    let handed = paged(CoveragePage::default(), before);
    let (counts, shown) = loaded_from(narrow, written_with_key_one_at(LATER), LATER, &handed);
    let counted = (counts.installed, counts.omitted, counts.freed);
    assert_eq!(counted, (2, 0, 0), "premise: nothing is omitted");
    let served = published().map(|(key, bytes)| (key, Some(bytes)));
    assert_eq!(shown, served, "premise: key 1 is served its exact bytes");
    assert_eq!(judged(&shown, &handed, &published()), Ok(()));
    assert_eq!(
        judged(
            &shown,
            &paged(CoveragePage::default(), saturated),
            &published()
        ),
        Err("a captured key on a saturated page is served")
    );
}

/// [`narrow`] under a hasher that routes key 1 to destination `ONE` and key 2 to destination `TWO` of the slot
/// reader's [`DESTINATIONS`]: the first key pair `(n, !n)`, of `n` below 4096, under which the two keys' fingerprints
/// reduce so. A storage draws its hash keys from the host when it starts, so a relaunch of [`narrow`] routes the two
/// captured entries, and with them fills the conversion's pieces, differently from run to run.
fn routed<const ONE: usize, const TWO: usize>() -> Storage<TestPlatform> {
    use crate::index::{KeyHasher, LANES, reduce};
    let destination = |hasher: &KeyHasher, n: u8| {
        let mut words = [0; LANES];
        hasher.fingerprints(std::slice::from_ref(&key(n)), &mut words);
        reduce(words[0], DESTINATIONS)
    };
    let hasher = (0u64..1 << 12)
        .map(|n| KeyHasher::with_key_pair(n, !n))
        .find(|hasher| (destination(hasher, 1), destination(hasher, 2)) == (ONE, TWO));
    let mut storage = narrow();
    storage.install_hasher(hasher.expect("a key pair routes the two keys so"));
    storage
}

/// [`routed`] for each of the nine ways the slot reader's three destinations can hold keys 1 and 2, in the order of
/// key 1's destination and then key 2's: routing `r` sends key 1 to destination `r / 3` and key 2 to `r % 3`.
const ROUTED: [fn() -> Storage<TestPlatform>; 9] = [
    routed::<0, 0>,
    routed::<0, 1>,
    routed::<0, 2>,
    routed::<1, 0>,
    routed::<1, 1>,
    routed::<1, 2>,
    routed::<2, 0>,
    routed::<2, 1>,
    routed::<2, 2>,
];

/// What a load omits and serves turns on the saturated pages alone, whatever page is saturated and however the slot
/// reader routes the two captured entries: for each choice of the saturated pages among the two that hold a captured
/// key, the page of key 1 alone, the page of key 2 alone, both and neither, and under each of the nine routings of
/// [`ROUTED`], the load installs the entries off the
/// saturated pages, omits and counts the entries on them, leaves one unit free for each omitted entry, and the judge
/// accepts what it showed against the page values and the published bytes. Asserts as a premise that a slot reader of
/// the session after the writer's, under each routing's storage, decodes keys 1 and 2 into the destinations the
/// routing names.
#[test]
fn a_load_omits_the_members_of_its_saturated_pages_under_every_routing_of_its_entries() {
    let (_, zero) = saturating(TWO);
    let (_, one) = saturating(ONE);
    let empty = CoveragePage::default();
    let choices = [
        paged(empty.clone(), one.clone()),
        paged(zero.clone(), empty.clone()),
        paged(zero, one),
        paged(empty.clone(), empty),
    ];
    let (_, entries, _) = written(2);
    for (routing, make) in ROUTED.into_iter().enumerate() {
        let load = decoded(&make(), &entries, entries[0].session + 1, false);
        let held = |n: u8| {
            let holds = |chunk: &Chunk| {
                chunk
                    .placed()
                    .any(|(_, entry, _)| entry.identity.key == key(n))
            };
            (load.shards.iter()).position(|chunks| chunks.iter().any(holds))
        };
        assert_eq!(
            [held(1), held(2)],
            [Some(routing / 3), Some(routing % 3)],
            "premise: the slot reader routes keys 1 and 2 as routing {routing} names"
        );
    }
    for pages in &choices {
        let gone = pages.iter().filter(|page| page.saturated).count() as u64;
        for (routing, make) in ROUTED.into_iter().enumerate() {
            let (counts, shown) = loaded_from(make, written(2), 0, pages);
            assert_eq!(
                (counts.installed, counts.omitted, counts.freed),
                (2 - gone, gone, gone),
                "routing {routing} under {pages:?}"
            );
            assert_eq!(
                judged(&shown, pages, &published()),
                Ok(()),
                "routing {routing} under {pages:?}"
            );
        }
    }
}

/// The keys a drawn load can publish: eight that [`PAGES`] places on the page of key 1, and eight that it places on
/// the page of key 2. None of them saturates a page.
const DRAWN: [(u16, [u8; 8]); 2] = [
    (ONE.0, [1, 10, 11, 13, 20, 26, 31, 35]),
    (TWO.0, [2, 19, 22, 27, 33, 37, 44, 46]),
];

/// The seeds of the drawn loads. The first saturates the page of key 1 alone, and the second saturates both pages.
const SEEDS: [u64; 2] = [4, 0];

/// What a seed draws for one load: the key, the version its fill begins at and the body length of each object the
/// writer publishes, in key order, and whether the page of key 1 and the page of key 2 are saturated.
#[derive(Debug)]
struct Drawn {
    keyed: Vec<(u8, u64, usize)>,
    saturated: [bool; 2],
}

/// The draw of `seed`: three to eight distinct keys of [`DRAWN`], so two at least lie on one page, each at version 0
/// or at one of 1 to [`LATER`] with equal odds and with 1 to 200 body bytes; and one page saturated, the other, or
/// both. The first object on the page of key 1, which both [`SEEDS`] saturate, has one unit of body bytes more, so it
/// fills two units where every other object fills one.
fn drawn(seed: u64) -> Drawn {
    let mut rng = crate::storage::seeded::SplitMix64::new(seed);
    let mut keys = DRAWN.map(|(_, keys)| keys).concat();
    let count = 3 + rng.below(6);
    let object = |_| {
        let n = keys.swap_remove(rng.below(keys.len() as u64) as usize);
        let version = rng.below(2) * (1 + rng.below(LATER));
        (n, version, 1 + rng.below(200) as usize)
    };
    let mut keyed: Vec<_> = (0..count).map(object).collect();
    keyed.sort_unstable();
    let pages = 1 + rng.below(3);
    let grown = keyed.iter_mut().find(|(n, ..)| DRAWN[0].1.contains(n));
    grown.expect("a seed draws a key of the page of key 1").2 += super::super::super::IO_UNIT;
    Drawn {
        keyed,
        saturated: [pages & 1 != 0, pages & 2 != 0],
    }
}

/// A warm load that is handed a coverage with a saturated page serves each captured entry off the saturated pages its
/// exact published bytes, at the entry's drawn length and version, and omits and counts each one on them. For each
/// of [`SEEDS`] the load ends open and the judge accepts what it showed for every captured key against the page
/// values and the published bytes, which the case writes from the draw; the load installs the entries off the
/// saturated pages, omits those on them and judges none expired, and after the fixture signals first Publish the units
/// of each omitted entry are free, two for the grown object and one for every other. Asserts as premises that each
/// page holds its keys of [`DRAWN`], that the captured keys and versions are the drawn ones, that the same capture
/// loaded under empty coverage omits nothing and serves every drawn entry its bytes, so no entry is live-only or
/// expired, which a load sets aside whatever its page, and that the seeds give each of five kinds of draw: two entries
/// on a saturated page, two on an unsaturated page beside a saturated one, a later version off the saturated pages,
/// both pages saturated with an entry on each, and an omitted entry of two units. Held to published bytes that differ
/// in one byte of the last drawn entry off the saturated pages, with an earlier one exact, the first load fails by the
/// judge's second rule. [`wide`] fixes its index hash keys, so a seed fixes the draw and the routing of its entries.
#[test]
fn a_load_serves_each_drawn_entry_off_its_saturated_pages_its_bytes_and_omits_the_others() {
    use super::super::super::cache::coverage::page_of;
    for (page, keys) in DRAWN {
        assert_eq!(keys.map(|n| page_of(&key(n), PAGES)), [page; 8], "premise");
    }
    let mut kinds = [false; 5];
    for seed in SEEDS {
        let draw = drawn(seed);
        let [one, two] = [ONE, TWO].map(|page| saturating(page).1);
        let value = |at: usize, value: CoveragePage| match draw.saturated[at] {
            true => value,
            false => CoveragePage::default(),
        };
        let pages = paged(value(1, two), value(0, one));
        let written = written_at(wide, &draw.keyed);
        let mut captured: Vec<_> = (written.1.iter())
            .map(|entry| (entry.key, entry.version))
            .collect();
        captured.sort();
        let keyed = draw.keyed.iter();
        let begun: Vec<_> = (keyed.clone())
            .map(|&(n, version, _)| (key(n), version))
            .collect();
        assert_eq!(captured, begun, "premise, seed {seed}: {draw:?}");
        let mut published: Vec<_> = (keyed.clone())
            .map(|&(n, _, len)| (key(n), payload(&key(n), &vec![n; len])))
            .collect();
        let empty = paged(CoveragePage::default(), CoveragePage::default());
        let (counts, shown) = loaded_on(wide, written.clone(), &empty);
        let count = draw.keyed.len() as u64;
        let all = Counts {
            installed: count,
            omitted: 0,
            expired: 0,
            freed: 0,
        };
        assert_eq!(
            (counts, judged(&shown, &empty, &published)),
            (all, Ok(())),
            "premise: every drawn entry is served under empty coverage, seed {seed}: {draw:?}"
        );
        let (counts, shown) = loaded_on(wide, written, &pages);
        assert_eq!(
            judged(&shown, &pages, &published),
            Ok(()),
            "seed {seed}: {draw:?}"
        );
        // The drawn entries on the page of key 1 and on the page of key 2.
        let on = DRAWN.map(|(_, keys)| keyed.clone().filter(|(n, ..)| keys.contains(n)).count());
        let omitted = (0..2).filter(|&at| draw.saturated[at]).map(|at| on[at]);
        let omitted = omitted.sum::<usize>() as u64;
        let served = |n: &u8| (0..2).any(|at| !draw.saturated[at] && DRAWN[at].1.contains(n));
        // A record's header, its four metadata bytes and a body of at most 200 bytes lie in one unit, so each whole
        // unit of a body adds one.
        let units = |len: usize| 1 + (len / super::super::super::IO_UNIT) as u64;
        let gone = keyed.clone().filter(|(n, ..)| !served(n));
        let freed = gone.map(|&(.., len)| units(len)).sum();
        let parted = Counts {
            installed: count - omitted,
            omitted,
            expired: 0,
            freed,
        };
        assert_eq!(counts, parted, "seed {seed}: {draw:?}");
        kinds[0] |= (0..2).any(|at| draw.saturated[at] && on[at] > 1);
        kinds[1] |= (0..2).any(|at| !draw.saturated[at] && on[at] > 1);
        kinds[2] |= keyed
            .clone()
            .any(|(n, version, _)| *version > 0 && served(n));
        kinds[3] |= draw.saturated == [true; 2] && on[0] > 0 && on[1] > 0;
        kinds[4] |= freed == omitted + 1;
        if seed == SEEDS[0] {
            let hit = |(n, ..): &(u8, u64, usize)| served(n);
            let (first, last) = (keyed.clone().position(hit), keyed.clone().rposition(hit));
            assert!(first < last, "premise: an earlier hit stays exact");
            published[last.unwrap()].1[0] ^= 1;
            assert_eq!(
                judged(&shown, &pages, &published),
                Err("a captured key that nothing excludes is missing or is served other bytes"),
                "held to published bytes that differ in one byte, seed {seed}: {draw:?}"
            );
        }
    }
    assert_eq!(
        kinds, [true; 5],
        "premise: the seeds give each kind of draw"
    );
}

/// A withdrawal that completes just before a stage's pool-gate try-lock is seen by the stage's read under the gate:
/// at the hold, an install and the commit the stage writes no table, moves no cursor and does not open.
#[test]
fn a_withdrawal_before_a_stage_s_gate_is_read_under_the_gate() {
    let (store, entries, _) = written(3);
    for at in [Stage::Hold, Stage::Install, Stage::Commit] {
        relaunch(&store, whole(&entries), |storage, volume, control| {
            reach(volume, control, at);
            let before = (units(storage), resident(storage));
            let cursors = progress(volume);
            super::WITHDRAW_BEFORE_GATE.with(|at| at.set(true));
            volume.warm_step();
            super::WITHDRAW_BEFORE_GATE.with(|at| at.set(false));
            assert_eq!(volume.readiness(), State::Withheld, "{at:?}");
            assert_ne!(volume.metadata_outcome(), MetadataOutcome::Open, "{at:?}");
            assert_eq!((units(storage), resident(storage)), before, "{at:?}");
            assert_eq!(progress(volume), cursors, "{at:?}");
            assert_eq!(writes(control), 0, "{at:?}");
        });
    }
}

/// `repeated` finds a repeat exactly when two words are equal, for words sharing their high bits, their low bits, or
/// neither, the word 0 included, at lengths around the empty and single-word cases, reusing one table across calls.
#[test]
fn repeated_finds_exactly_the_equal_words() {
    let mut rng = super::super::super::seeded::SplitMix64::new(1151);
    let mut table = super::Seen::default();
    let repeated = |words: &[u64], table: &mut super::Seen| {
        table.begin(words.len());
        words.iter().any(|&word| table.repeats(word))
    };
    for round in 0..600 {
        let len = match round % 5 {
            0 => rng.below(3) as usize,
            _ => rng.below(3000) as usize,
        };
        let mut words: Vec<u64> = (0..len)
            .map(|_| match round % 3 {
                0 => rng.next_u64(),
                1 => rng.below(1 << 20) << 44,
                _ => rng.below(1 << 12),
            })
            .collect();
        if round % 2 == 0 && len >= 2 {
            let (from, to) = (
                rng.below(len as u64) as usize,
                rng.below(len as u64) as usize,
            );
            words[to] = words[from];
        }
        let mut sorted = words.clone();
        sorted.sort_unstable();
        let expected = sorted.windows(2).any(|pair| pair[0] == pair[1]);
        assert_eq!(repeated(&words, &mut table), expected, "round {round}");
    }
    for (words, expected) in [
        (&[0, 7, 9][..], false),
        (&[5, 0, 3, 0][..], true),
        (&[0][..], false),
        (&[0, 0][..], true),
        (&[4, 0, 8][..], false),
    ] {
        assert_eq!(repeated(words, &mut table), expected, "words {words:?}");
    }
}

/// What a storage's finalization returned.
type Finalized = Result<super::super::super::Finalization, super::super::super::FinalizeError>;

/// At `Stage::Commit`, the warm attempt has published all three pairs and still awaits `LoadComplete`. The helper
/// commits if `commit` is true and withdraws otherwise, then releases the volume.
fn released_after_its_publication(
    commit: bool,
) -> (
    Storage<TestPlatform>,
    super::super::super::BufferArena<TestPlatform>,
) {
    let (store, entries, _) = written(3);
    let storage = narrow();
    let buffers = arena_with(4, 9);
    {
        let (mut volume, control) = attach_over(&storage, &buffers, &store).unwrap();
        let load = decoded(&storage, &entries, volume.authority.session().get(), false);
        volume.assume_warm(load, fenced(&[])).unwrap();
        PARK.with(|park| park.set(true));
        reach(&mut volume, &control, Stage::Commit);
        PARK.with(|park| park.set(false));
        assert_eq!(
            progress(&volume).1.iter().sum::<usize>(),
            entries.len(),
            "premise: every pair is published"
        );
        assert_eq!(volume.readiness(), State::Loading, "premise: no commit");
        assert_eq!(resident(&storage), entries.len());
        if commit {
            reach(&mut volume, &control, Stage::Done);
            assert_eq!(volume.readiness(), State::Loaded, "premise: the commit");
        } else {
            assert_eq!(storage.withdraw(), State::Withheld);
        }
        let mut out = Vec::with_capacity(16);
        for _ in 0..64 {
            if matches!(
                volume.close(),
                super::super::super::QuiesceProgress::Quiesced(_)
            ) {
                break;
            }
            control.tick(64);
            let _ = volume.poll_storage(0, &mut out);
            out.clear();
        }
        assert!(volume.release().is_ok());
    }
    (storage, buffers)
}

/// Runs a warm attempt of three entries to its commit stage, after every pair was published and before
/// `LoadComplete`, then either ends it there by withdrawal or, with `commit`, lets it commit; releases the volume and
/// closes admission. With `sweep`, the close service then runs to a complete report twice, with certification and
/// slot service after each call. Returns the units free after the release and after the service, the finalization's
/// result and the unmap count.
fn closed_after_its_publication(
    commit: bool,
    sweep: bool,
) -> ((u64, u64), (u64, u64), Finalized, usize) {
    use super::super::super::budget::WorkBudget;
    use super::super::super::publication_tests::drain;
    use super::super::super::test_platform::Op;
    let (mut storage, _buffers) = released_after_its_publication(commit);
    let platform_log = storage.platform.log();
    let held = units(&storage);
    storage.close();
    drain(&storage);
    if sweep {
        for _ in 0..2 {
            let report = storage
                .close_service(&mut WorkBudget::new(1 << 16))
                .unwrap();
            assert!(report.complete, "premise: {report:?}");
            drain(&storage);
        }
    }
    let serviced = units(&storage);
    let ended = storage.finalize(&mut WorkBudget::new(1 << 16));
    (held, serviced, ended, platform_log.ranges(Op::Unmap).len())
}

#[test]
fn a_close_behind_a_warm_attempt_ended_past_its_publication_keeps_the_storage_mapped_and_frees_the_arena()
 {
    use super::super::super::test_platform::Op;
    use super::super::super::{CloseBlockers, CloseRefusal, Released};
    let (mut storage, buffers) = released_after_its_publication(false);
    let log = storage.platform.log();
    let installed = CloseBlockers {
        held_slots: 3,
        ..CloseBlockers::default()
    };
    assert_eq!(storage.close_out(), Err(CloseRefusal::Held(installed)));
    assert_eq!(log.ranges(Op::Unmap), []);
    assert!(log.live_bytes() > 0);
    assert_eq!(storage.mapped_bytes(), log.live_bytes());
    assert!(matches!(buffers.release(), Ok(Released::Complete)));
}

/// ENDED-HOLDS past the publication: a warm attempt withdrawn after it published every pair and before its commit
/// leaves its installed slots anchored, so the storage's finalization reports them blocked and releases no extent.
#[test]
fn a_storage_after_a_warm_attempt_ended_past_its_publication_finalizes_blocked() {
    let (held, serviced, ended, unmaps) = closed_after_its_publication(false, false);
    assert_eq!(serviced, held, "the ended attempt frees no extent");
    assert_eq!(
        ended,
        Ok(super::super::super::Finalization::Blocked(
            super::super::super::Blockers {
                held_slots: 3,
                ..Default::default()
            }
        ))
    );
    assert_eq!(unmaps, 0);
}

/// ENDED-HOLDS under the close service: the storage of a warm attempt that ended after its publication and before its
/// commit keeps the attempt's installed slots until it drops, so the close service frees none of their extents and
/// the finalization after it reports them blocked and unmaps nothing.
#[test]
fn the_close_service_frees_no_slot_of_a_warm_attempt_ended_past_its_publication() {
    let (held, serviced, ended, unmaps) = closed_after_its_publication(false, true);
    assert_eq!(serviced, held, "the ended attempt frees no extent");
    assert_eq!(
        ended,
        Ok(super::super::super::Finalization::Blocked(
            super::super::super::Blockers {
                held_slots: 3,
                ..Default::default()
            }
        ))
    );
    assert_eq!(unmaps, 0);
}

/// The hold ends at the commit: the close service removes every pair of a warm attempt that committed and returns its
/// extents, so the storage's finalization drains.
#[test]
fn the_close_service_returns_the_slots_of_a_committed_warm_attempt() {
    let (held, serviced, ended, _) = closed_after_its_publication(true, true);
    assert_eq!(
        (serviced.0, serviced.1),
        (held.0 + 3, held.1 + 3),
        "each restored extent returns"
    );
    assert_eq!(ended, Ok(super::super::super::Finalization::Drained));
}

/// A finalization call whose allowance ends after a clean inspection closes admission and keeps that inspection, so
/// no warm attempt may install a slot behind it: either the attach is refused `Closed` and the next call drains, or
/// the slots an ended attempt left installed are reported blocked with no extent released.
#[test]
fn a_clean_inspection_is_never_followed_by_a_warm_install_it_misses() {
    use super::super::super::budget::WorkBudget;
    use super::super::super::test_platform::{Op, blocked, finalize};
    use super::super::super::{Finalization, FinalizeError, Phase};
    // The largest allowance that pays the whole inspection of a `narrow` storage and no release position.
    let mut inspection = 0;
    while narrow().finalize(&mut WorkBudget::new(inspection + 1))
        == Err(FinalizeError::BudgetExhausted)
    {
        inspection += 1;
    }
    let (store, entries, _) = written(3);
    let mut storage = narrow();
    let platform_log = storage.platform.log();
    assert_eq!(
        storage.finalize(&mut WorkBudget::new(inspection)),
        Err(FinalizeError::BudgetExhausted)
    );
    assert!(storage.is_closed());
    assert_eq!(storage.phase(), Phase::Live);
    let buffers = arena_with(4, 9);
    let installed = match attach_over(&storage, &buffers, &store) {
        Err(refusal) => {
            assert_eq!(refusal, super::super::AttachError::Closed);
            false
        }
        Ok((mut volume, control)) => {
            let load = decoded(&storage, &entries, volume.authority.session().get(), false);
            volume.assume_warm(load, fenced(&[])).unwrap();
            PARK.with(|park| park.set(true));
            reach(&mut volume, &control, Stage::Publish);
            PARK.with(|park| park.set(false));
            assert_eq!(storage.withdraw(), State::Withheld);
            let mut out = Vec::with_capacity(16);
            for _ in 0..64 {
                if matches!(
                    volume.close(),
                    super::super::super::QuiesceProgress::Quiesced(_)
                ) {
                    break;
                }
                control.tick(64);
                let _ = volume.poll_storage(0, &mut out);
                out.clear();
            }
            assert!(volume.release().is_ok());
            true
        }
    };
    assert_eq!(
        resident(&storage),
        if installed { entries.len() } else { 0 }
    );
    if installed {
        assert_eq!(
            blocked(&mut storage),
            super::super::super::Blockers {
                held_slots: entries.len(),
                ..Default::default()
            }
        );
        assert!(platform_log.ranges(Op::Unmap).is_empty());
    } else {
        assert_eq!(finalize(&mut storage), Ok(Finalization::Drained));
    }
}

/// Reaches the install stage over a written set of three, plants a domain tail past the slot table so the install's
/// fold indexes past the records under the capture hold, runs `call` on the volume, and returns the capture mutex's
/// state after it.
fn capture_after_a_fold_panic(
    call: impl FnOnce(&mut TestVolume<'_, '_>, &SimControl),
) -> Result<(), super::super::super::gate::GateError> {
    let (store, entries, _) = written(3);
    relaunch(&store, whole(&entries), |storage, volume, control| {
        reach(volume, control, Stage::Install);
        assert!(
            storage.pool().capture_lock().is_ok(),
            "premise: capture serialization is free and sound before the install"
        );
        let mut access = storage.pool().try_lock_quiet().unwrap();
        access.tables().domain.tail = storage.pool().records().len() as u32 + 5;
        access.release();
        call(volume, control);
        storage.pool().capture_lock().map(drop)
    })
}

/// Capture serialization's poison rule (`Pool::capture_lock`, "# Errors": "`GateError::Poisoned` if a holder
/// panicked while holding it"): the warm install's fold panics on a malformed domain tail while the tick holds the
/// capture mutex, and capture serialization is terminal after it.
#[test]
fn a_panicking_install_fold_poisons_capture_serialization() {
    use super::super::super::gate::GateError;
    let capture = capture_after_a_fold_panic(|volume, control| {
        let caught =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tick(volume, control)));
        assert!(caught.is_err(), "premise: the install's fold panics");
    });
    assert_eq!(capture, Err(GateError::Poisoned));
}

/// The same tick made by a destructor of a thread that is already unwinding, its panic caught there: capture
/// serialization is terminal after it, as on a thread that is not unwinding (`Capture::poison`: "Each runs it itself
/// because a mutex guard taken by a thread that was already unwinding leaves its mutex unpoisoned on drop").
#[test]
fn a_panicking_install_fold_poisons_capture_serialization_even_during_unwinding() {
    use super::super::super::gate::GateError;
    let capture = capture_after_a_fold_panic(|volume, control| {
        struct TicksOnDrop<'v, 'a, 'b>(&'v mut TestVolume<'a, 'b>, &'v SimControl);
        impl Drop for TicksOnDrop<'_, '_, '_> {
            fn drop(&mut self) {
                assert!(std::thread::panicking());
                let (volume, control) = (&mut *self.0, self.1);
                let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    tick(volume, control)
                }));
                assert!(caught.is_err(), "premise: the install's fold panics");
            }
        }
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ticker = TicksOnDrop(volume, control);
            panic!("an unrelated panic with a live ticker");
        }));
        assert!(outcome.is_err());
    });
    assert_eq!(capture, Err(GateError::Poisoned));
}

/// The install's hold folds each lane's sublist onto the policy list on the thread that ticks; a list tail outside the slot records panics that fold under the pool gate, and the panic poisons the gate (`gate.rs`: "A holder that panics poisons the gate on release"), also in a tick made by a destructor while its thread unwinds from another panic: the guard, taken during the unwind, would release open on drop.
#[test]
fn an_install_fold_over_a_malformed_policy_tail_poisons_the_gate_even_during_unwinding() {
    struct CallsOnDrop<'c, F: FnMut()> {
        call: F,
        panicked: &'c std::cell::Cell<bool>,
    }
    impl<F: FnMut()> Drop for CallsOnDrop<'_, F> {
        fn drop(&mut self) {
            let called = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.call)()));
            self.panicked.set(called.is_err());
        }
    }
    for unwinding in [false, true] {
        let (store, entries, _) = written(3);
        relaunch(&store, whole(&entries), |storage, volume, control| {
            reach(volume, control, Stage::Install);
            let live = storage.live_pool().unwrap();
            let mut access = live.lock().unwrap();
            access.tables().domain.tail = live.records().len() as u32;
            access.release();
            let panicked = std::cell::Cell::new(false);
            let caller = CallsOnDrop {
                call: || tick(volume, control),
                panicked: &panicked,
            };
            if unwinding {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _caller = caller;
                    panic!("an unrelated panic with a live caller");
                }));
                assert!(outcome.is_err());
            } else {
                drop(caller);
            }
            assert!(
                panicked.get(),
                "premise: the install's fold panicked, unwinding={unwinding}"
            );
            assert!(
                matches!(
                    live.try_lock_quiet(),
                    Err(super::super::super::gate::GateError::Poisoned)
                ),
                "the fold's panic poisons the gate, unwinding={unwinding}"
            );
        });
    }
}

/// The conservation snapshot reads a storage inside a warm load as
/// unreadable: an attempt withdrawn at its install stage, before its commit,
/// keeps its hold for the storage's life. A load that committed and went
/// live restores tables and bindings the judge passes.
#[test]
fn the_conservation_snapshot_refuses_an_uncommitted_warm_load_and_passes_a_committed_one() {
    use super::super::super::conservation::{Fault, Holdings};
    let (store, entries, _) = written(3);
    relaunch(&store, whole(&entries), |storage, volume, control| {
        reach(volume, control, Stage::Install);
        assert_eq!(storage.withdraw(), State::Withheld);
        for _ in 0..8 {
            tick(volume, control);
        }
        assert_ne!(volume.metadata_outcome(), MetadataOutcome::Open);
        let mut holdings = Holdings::default();
        storage.holdings_into(&mut holdings);
        assert_eq!(
            holdings.judge(&[]),
            Err(Fault::Unreadable("the storage is inside a warm load"))
        );
    });
    relaunch(&store, whole(&entries), |storage, volume, control| {
        settle(volume, control);
        live(storage, volume);
        assert_eq!(resident(storage), entries.len(), "premise: restored slots");
        let mut bindings = Vec::new();
        storage.bindings_into(&mut bindings).unwrap();
        assert_eq!(bindings.len(), entries.len(), "premise: restored bindings");
        let mut holdings = Holdings::default();
        storage.holdings_into(&mut holdings);
        assert_eq!(holdings.judge(&bindings), Ok(()));
    });
}

type Caused = (
    MetadataOutcome,
    (Option<LoadCause>, Option<ClockReason>),
    String,
    (u64, u64, u64),
);

fn caused_by(edit: impl FnOnce(&mut SlotLoad), (untrusted, absent): (bool, bool)) -> Caused {
    let (store, mut entries, _) = written(2);
    for entry in entries.iter_mut().filter(|_| absent) {
        (entry.deadline_ns, entry.lifetime_ms) = (0, 0);
    }
    relaunch(
        &store,
        |storage, _| {
            let mut load = handed(storage, entries);
            edit(&mut load);
            load
        },
        |_, volume, control| {
            if untrusted {
                volume.clock = super::super::clock::Clock::new(
                    super::super::super::portable::scripted::ScriptedClock::untrusted(),
                );
            }
            settle(volume, control);
            let warm = volume.recovery_record().warm;
            (
                volume.metadata_outcome(),
                (warm.cause, warm.reason),
                volume.open_reason().to_string(),
                (warm.suffix_unread, warm.suffix_missed, warm.suffix_overlong),
            )
        },
    )
}

fn reason(refusal: LoadRefusal, cause: Option<LoadCause>) -> String {
    let code = format!("LoadRefusal::{refusal:?}");
    match cause {
        Some(cause) => format!("{code} cause={cause:?}"),
        None => code,
    }
}

fn shown(refusal: LoadRefusal, cause: Option<LoadCause>, clocked: Option<ClockReason>) -> String {
    match clocked {
        Some(clocked) => format!("{} {clocked}", reason(refusal, cause)),
        None => reason(refusal, cause),
    }
}

fn other_encoding_beside_a_withheld_slot_entry(load: &mut SlotLoad) {
    load.suffix.other = vec![5];
    load.slot_withheld = 1;
}

fn other_encoding_beside_a_withheld_suffix_entry(load: &mut SlotLoad) {
    load.suffix.other = vec![5];
    load.suffix.withheld += 1;
}

#[test]
fn each_refusal_the_stage_chooses_records_its_cause_and_the_reason_prints_it() {
    use super::super::super::record::HeaderMismatch;
    use super::super::super::recovery::LoadCause::{Clock, Limit, Saved};
    use super::super::super::recovery::checkpoint::{Damage, UnitDamage};
    use super::super::super::recovery::delta::BlockHole;
    use super::super::super::recovery::delta_replay::Hole;
    type Edit = fn(&mut SlotLoad);
    type Case = (
        &'static str,
        Edit,
        bool,
        LoadRefusal,
        Option<LoadCause>,
        (u64, u64, u64),
    );
    fn holes(lsns: &[u64]) -> Vec<Hole> {
        let cause = BlockHole::Content;
        lsns.iter().map(|&lsn| Hole { lsn, cause }).collect()
    }
    let cases: [Case; 24] = [
        (
            "a saved verdict",
            |load| (load.verdict, load.cause) = (Err(LoadRefusal::Key), Some(Saved)),
            false,
            LoadRefusal::Key,
            Some(Saved),
            (0, 0, 0),
        ),
        (
            "a limit verdict",
            |load| (load.verdict, load.cause) = (Err(LoadRefusal::Entries), Some(Limit)),
            false,
            LoadRefusal::Entries,
            Some(Limit),
            (0, 0, 0),
        ),
        (
            "a final-set limit verdict beside a failed read",
            |load| {
                (load.verdict, load.cause) = (Err(LoadRefusal::Entries), Some(Limit));
                load.mark_final_set();
                (load.suffix.unread, load.suffix.missed) = (vec![1], 1);
            },
            false,
            LoadRefusal::Unreadable,
            None,
            (1, 1, 0),
        ),
        (
            "a final-set limit verdict beside a suffix past its region",
            |load| {
                (load.verdict, load.cause) = (Err(LoadRefusal::Entries), Some(Limit));
                load.mark_final_set();
                (load.suffix.unread, load.suffix.overlong) = (vec![4], 1);
            },
            false,
            LoadRefusal::Entries,
            Some(Limit),
            (1, 0, 1),
        ),
        (
            "a final-set limit verdict beside a failed read and a suffix past its region",
            |load| {
                (load.verdict, load.cause) = (Err(LoadRefusal::Entries), Some(Limit));
                load.mark_final_set();
                (load.suffix.unread, load.suffix.missed) = (vec![4, 2], 1);
                load.suffix.overlong = 1;
            },
            false,
            LoadRefusal::Unreadable,
            Some(Saved),
            (2, 1, 1),
        ),
        (
            "a replaced verdict that keeps a final-set mark beside a failed read",
            |load| {
                load.mark_final_set();
                (load.verdict, load.cause) = (Err(LoadRefusal::StaleWrite), None);
                (load.suffix.unread, load.suffix.missed) = (vec![1], 1);
            },
            false,
            LoadRefusal::StaleWrite,
            None,
            (1, 1, 0),
        ),
        (
            "a failed read",
            |load| (load.suffix.unread, load.suffix.missed) = (vec![1], 1),
            false,
            LoadRefusal::Unreadable,
            None,
            (1, 1, 0),
        ),
        (
            "a suffix past its region",
            |load| (load.suffix.unread, load.suffix.overlong) = (vec![4], 1),
            false,
            LoadRefusal::Unreadable,
            Some(Saved),
            (1, 0, 1),
        ),
        (
            "a suffix past its region with one failed read inside it",
            |load| {
                load.suffix.unread = vec![4, 2];
                (load.suffix.missed, load.suffix.overlong) = (1, 1);
            },
            false,
            LoadRefusal::Unreadable,
            Some(Saved),
            (2, 1, 1),
        ),
        (
            "a block of the other encoding",
            |load| load.suffix.other = vec![5],
            false,
            LoadRefusal::OtherEncoding,
            Some(Limit),
            (0, 0, 0),
        ),
        (
            "a suffix whose standing records pass the replay's bound",
            |load| load.suffix.crowded = Some(3),
            false,
            LoadRefusal::Entries,
            Some(Limit),
            (0, 0, 0),
        ),
        (
            "a suffix whose standing records pass the replay's bound beside damage",
            |load| (load.suffix.crowded, load.suffix.damage) = (Some(3), holes(&[3])),
            false,
            LoadRefusal::StaleWrite,
            Some(Saved),
            (0, 0, 0),
        ),
        (
            "damaged suffix history",
            |load| load.suffix.damage = holes(&[3]),
            false,
            LoadRefusal::StaleWrite,
            Some(Saved),
            (0, 0, 0),
        ),
        (
            "an insert past only the limits",
            |load| (load.suffix.damage, load.suffix.limited) = (holes(&[3]), vec![3]),
            false,
            LoadRefusal::StaleWrite,
            Some(Limit),
            (0, 0, 0),
        ),
        (
            "two damage holes, one of them an insert past only the limits",
            |load| (load.suffix.damage, load.suffix.limited) = (holes(&[3, 9]), vec![3]),
            false,
            LoadRefusal::StaleWrite,
            Some(Saved),
            (0, 0, 0),
        ),
        (
            "a failed data unit that left no whole slot entry",
            |load| {
                load.damage = Some(Damage {
                    first: UnitDamage::Chunk { unit: 2 },
                    failed: vec![2],
                    unread: Vec::new(),
                    other: false,
                })
            },
            false,
            LoadRefusal::StaleWrite,
            Some(Saved),
            (0, 0, 0),
        ),
        (
            "failed units of the other encoding that left no whole slot entry",
            |load| {
                load.damage = Some(Damage {
                    first: UnitDamage::Header {
                        unit: 0,
                        mismatch: HeaderMismatch::Key,
                    },
                    failed: vec![0, 1, 2],
                    unread: Vec::new(),
                    other: true,
                })
            },
            false,
            LoadRefusal::StaleWrite,
            Some(Limit),
            (0, 0, 0),
        ),
        (
            "a withheld slot entry",
            |load| load.slot_withheld = 1,
            false,
            LoadRefusal::Unrestorable,
            Some(Saved),
            (0, 0, 0),
        ),
        (
            "a withheld suffix entry beside a block that its two reads leave unread",
            |load| {
                load.suffix.withheld += 1;
                (load.suffix.unread, load.suffix.missed) = (vec![1], 1);
            },
            false,
            LoadRefusal::Unreadable,
            None,
            (1, 1, 0),
        ),
        (
            "a block of the other encoding beside a withheld slot entry",
            other_encoding_beside_a_withheld_slot_entry,
            false,
            LoadRefusal::OtherEncoding,
            Some(Limit),
            (0, 0, 0),
        ),
        (
            "a block of the other encoding beside a withheld suffix entry",
            other_encoding_beside_a_withheld_suffix_entry,
            false,
            LoadRefusal::OtherEncoding,
            Some(Limit),
            (0, 0, 0),
        ),
        (
            "the clock's verdict",
            |_| {},
            true,
            LoadRefusal::Unrestorable,
            Some(Clock),
            (0, 0, 0),
        ),
        (
            "an inconsistent slot under limits that fail their own check",
            |load| {
                (load.verdict, load.cause) = (Err(LoadRefusal::StaleWrite), None);
                load.suffix.unread = vec![0];
            },
            false,
            LoadRefusal::StaleWrite,
            None,
            (1, 0, 0),
        ),
        (
            "a consistent slot under limits that fail their own check",
            |load| {
                (load.verdict, load.cause) = (Err(LoadRefusal::Limits), None);
                load.suffix.unread = vec![0];
            },
            false,
            LoadRefusal::Limits,
            None,
            (1, 0, 0),
        ),
    ];
    for (name, edit, untrusted, refusal, cause, counts) in cases {
        // Cases starting with `untrusted == false` expect the same refusal under either clock verdict.
        for untrusted in [false, true].into_iter().skip(usize::from(untrusted)) {
            for absent in [false, true]
                .into_iter()
                .take(1 + usize::from(cause != Some(Clock)))
            {
                let name = format!("{name}, clock untrusted: {untrusted}, pairs absent: {absent}");
                let (outcome, recorded, open, counted) = caused_by(edit, (untrusted, absent));
                let clocked =
                    (cause == Some(Clock)).then_some(ClockReason::Other(ClockOther::Provider(
                        crate::storage::portable::ProviderCause::new(Untrusted::NoSnapshot)
                            .expect("a provider cause"),
                    )));
                assert_eq!(outcome, MetadataOutcome::Unloadable(refusal), "{name}");
                assert_eq!(recorded, (cause, clocked), "{name}");
                let account = match counts.1 {
                    0 => String::new(),
                    missed => format!(
                        " unread_units=0 first_unread_unit=- unread_blocks={missed} first_unread_lsn=- \
                         disputed_units=0 disputed_blocks=0 second_reads=0 first_unit_read=- first_lsn_read=-"
                    ),
                };
                assert_eq!(
                    open,
                    format!("{}{account}", shown(refusal, cause, clocked)),
                    "{name}: an assumed load reads no suffix, so its account names no LSN and no second read"
                );
                assert_eq!(counted, counts, "{name}: unread, missed and overlong");
            }
        }
    }
}

#[test]
fn control_a_stage_that_reads_a_withheld_entry_ahead_of_the_other_encoding_fails_both_rows() {
    use super::super::super::recovery::LoadCause::{Limit, Saved};
    type Edit = fn(&mut SlotLoad);
    let ended = |edit: Edit, plant: bool| {
        super::WITHHELD_AHEAD_OF_ENCODING.with(|armed| armed.set(plant));
        let (outcome, (cause, _), ..) = caused_by(edit, (false, false));
        super::WITHHELD_AHEAD_OF_ENCODING.with(|armed| armed.set(false));
        (outcome, cause)
    };
    let other = || {
        let refusal = LoadRefusal::OtherEncoding;
        (MetadataOutcome::Unloadable(refusal), Some(Limit))
    };
    let withheld = || {
        let refusal = LoadRefusal::Unrestorable;
        (MetadataOutcome::Unloadable(refusal), Some(Saved))
    };
    let both: [Edit; 2] = [
        other_encoding_beside_a_withheld_slot_entry,
        other_encoding_beside_a_withheld_suffix_entry,
    ];
    for (row, edit) in both.into_iter().enumerate() {
        assert_eq!(ended(edit, false), other(), "row {row}");
        assert_eq!(
            ended(edit, true),
            withheld(),
            "row {row}: a withheld entry was read ahead of a block of the other encoding"
        );
    }
    let alone: [(Edit, bool); 3] = [
        (|load| load.suffix.other = vec![5], false),
        (|load| load.slot_withheld = 1, true),
        (
            |load| {
                other_encoding_beside_a_withheld_suffix_entry(load);
                load.suffix.other.clear();
            },
            true,
        ),
    ];
    for (row, (edit, holds)) in alone.into_iter().enumerate() {
        let expected = if holds { withheld() } else { other() };
        for plant in [false, true] {
            assert_eq!(ended(edit, plant), expected, "row {row}, plant {plant}");
        }
    }
}

#[test]
fn a_stage_refused_for_the_clock_records_the_reason_of_its_reading_and_sample() {
    use super::super::super::portable::scripted::{ScriptedClock, TEST_EARLIEST};
    use super::super::super::portable::{
        ClockContract, ClockContractFailure, ClockInput, Reading, Trust,
    };
    type Reads = fn(&ClockContract) -> Reading;
    fn trusted(earliest: u64, latest: u64) -> Reading {
        Reading {
            earliest,
            latest,
            trust: Trust::Trusted,
        }
    }
    let cases: [(&str, Reads, Option<u64>, ClockReason); 10] = [
        (
            "an absent segment",
            |_| Reading::untrusted(Untrusted::Missing),
            Some(1),
            ClockReason::MissingInput(ClockInput::Segment),
        ),
        (
            "an unreadable marker device",
            |_| Reading::untrusted(Untrusted::MarkerUnavailable),
            Some(1),
            ClockReason::MissingInput(ClockInput::Marker),
        ),
        (
            "a missing sample ahead of a trusted reading",
            |_| trusted(TEST_EARLIEST, TEST_EARLIEST + 2_000_000),
            None,
            ClockReason::MissingInput(ClockInput::Sample),
        ),
        (
            "an absent segment with no sample",
            |_| Reading::untrusted(Untrusted::Missing),
            None,
            ClockReason::MissingInput(ClockInput::Segment),
        ),
        (
            "the writer's order",
            |_| Reading::untrusted(Untrusted::UnorderedWriter),
            Some(1),
            ClockReason::WriterOrder,
        ),
        (
            "a reading one nanosecond wider than the contract",
            |contract| {
                trusted(
                    TEST_EARLIEST,
                    TEST_EARLIEST + contract.max_uncertainty_ns + 1,
                )
            },
            Some(1),
            ClockReason::Contract(ClockContractFailure::WidthExceeded),
        ),
        (
            "a reading wider than the contract with no sample",
            |contract| {
                trusted(
                    TEST_EARLIEST,
                    TEST_EARLIEST + contract.max_uncertainty_ns + 1,
                )
            },
            None,
            ClockReason::MissingInput(ClockInput::Sample),
        ),
        (
            "a reading with reversed bounds",
            |_| trusted(TEST_EARLIEST + 1, TEST_EARLIEST),
            Some(1),
            ClockReason::Contract(ClockContractFailure::WidthExceeded),
        ),
        (
            "another cause",
            |_| Reading::untrusted(Untrusted::Stale),
            Some(1),
            ClockReason::Other(ClockOther::Provider(
                crate::storage::portable::ProviderCause::new(Untrusted::Stale)
                    .expect("a provider cause"),
            )),
        ),
        (
            "another cause with no sample",
            |_| Reading::untrusted(Untrusted::NoSnapshot),
            None,
            ClockReason::Other(ClockOther::Provider(
                crate::storage::portable::ProviderCause::new(Untrusted::NoSnapshot)
                    .expect("a provider cause"),
            )),
        ),
    ];
    let refusal = LoadRefusal::Unrestorable;
    for (name, reads, sample, expected) in cases {
        let (store, entries, _) = written(2);
        relaunch(&store, whole(&entries), |storage, volume, control| {
            let (clock, script) = ScriptedClock::with_script();
            let later = Reading::untrusted(Untrusted::UnboundedBracket);
            script.queue(&[reads(&storage.clock), later]);
            volume.clock = super::super::clock::Clock::new(clock);
            storage.platform.ticks(&[sample]);
            script.observe(|| 0);
            settle(volume, control);
            assert_eq!(script.observed().len(), 1, "{name}: one provider read");
            assert!(
                volume.metadata.helpers.is_none(),
                "{name}: no helper started"
            );
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Unloadable(refusal),
                "{name}"
            );
            let warm = volume.recovery_record().warm;
            let clocked = (Some(LoadCause::Clock), Some(expected));
            assert_eq!((warm.cause, warm.reason), clocked, "{name}");
            assert_eq!(
                volume.open_reason().to_string(),
                shown(refusal, clocked.0, clocked.1),
                "{name}"
            );
        });
    }
}

#[test]
fn each_refusal_of_the_conversion_records_its_cause_and_the_reason_prints_it() {
    use super::super::super::recovery::LoadCause::{Clock, Limit, Saved};
    let (store, entries, _) = written(2);
    let payload_units = narrow().pool().descriptor().geometry.payload_units();
    fn at(start: u64, units: u32) -> Vec<u64> {
        vec![super::ExtentLocator::new(start, units).unwrap().bits()]
    }
    let cases: [(Planted, LoadRefusal, Option<LoadCause>); 11] = [
        (
            |entry, _| entry.lifetime_ms = 0,
            LoadRefusal::Unrestorable,
            Some(Saved),
        ),
        (
            |entry, _| entry.deadline_ns = 0,
            LoadRefusal::Unrestorable,
            Some(Saved),
        ),
        (
            |entry, _| entry.extents.push(entry.extents[0]),
            LoadRefusal::Unrestorable,
            Some(Limit),
        ),
        (
            |entry, units| entry.extents = at(units - 2, 2),
            LoadRefusal::Unrestorable,
            Some(Limit),
        ),
        (
            |entry, _| entry.session += 1 << 32,
            LoadRefusal::Unrestorable,
            Some(Saved),
        ),
        (
            |entry, _| entry.deadline_ns = u64::MAX / 2,
            LoadRefusal::Unrestorable,
            Some(Clock),
        ),
        (
            |entry, _| entry.extents = at(5, 0),
            LoadRefusal::Bounds,
            None,
        ),
        (
            |entry, _| entry.tail = super::IO_UNIT as u16,
            LoadRefusal::Bounds,
            None,
        ),
        (
            |entry, _| {
                entry.lifetime_ms = 0;
                entry.extents.push(entry.extents[0]);
            },
            LoadRefusal::Unrestorable,
            Some(Saved),
        ),
        (
            |entry, _| {
                entry.deadline_ns = u64::MAX / 2;
                entry.extents.push(entry.extents[0]);
            },
            LoadRefusal::Unrestorable,
            Some(Clock),
        ),
        (
            |entry, units| {
                entry.session += 1 << 32;
                entry.extents = at(units - 2, 2);
            },
            LoadRefusal::Unrestorable,
            Some(Saved),
        ),
    ];
    for (at, (edit, refusal, cause)) in cases.into_iter().enumerate() {
        let mut entry = entries[0].clone();
        edit(&mut entry, payload_units);
        let load = vec![entry, entries[1].clone()];
        relaunch(
            &store,
            |storage, _| handed(storage, load),
            |_, volume, control| {
                settle(volume, control);
                assert_eq!(
                    volume.metadata_outcome(),
                    MetadataOutcome::Unloadable(refusal),
                    "case {at}"
                );
                let warm = volume.recovery_record().warm;
                let clocked =
                    (cause == Some(Clock)).then_some(ClockReason::Other(ClockOther::BackwardStep));
                assert_eq!((warm.cause, warm.reason), (cause, clocked), "case {at}");
                let open = volume.open_reason().to_string();
                assert_eq!(open, shown(refusal, cause, clocked), "case {at}");
            },
        );
    }
}

#[test]
fn on_a_sealed_area_a_refusal_of_the_conversion_reads_the_cold_root_for_saved_and_limit_alone() {
    use super::super::super::device::BlockWrite;
    use super::super::super::recovery::LoadCause::{Clock, Limit, Saved};
    use super::super::super::volume_fixture::OneBlock;
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, entries, _) = written(2);
    let pair = [0, 4096];
    let behind = [0, 4096, 8192, 12_288, 16_384, 8192, 12_288, 16_384, 0];
    let cases: [(Planted, Option<LoadCause>, &[u64]); 3] = [
        (|entry, _| entry.lifetime_ms = 0, Some(Saved), &behind),
        (
            |entry, _| entry.extents.push(entry.extents[0]),
            Some(Limit),
            &behind,
        ),
        (
            |entry, _| entry.deadline_ns = u64::MAX / 2,
            Some(Clock),
            &[],
        ),
    ];
    for (edit, cause, cold) in cases {
        let mut entry = entries[0].clone();
        edit(&mut entry, 0);
        let load = vec![entry, entries[1].clone()];
        let before = store.borrow().clone();
        relaunch(
            &store,
            |storage, _| handed(storage, load),
            |_, volume, control| {
                let case = format!("{cause:?}");
                let mut at_refusal = None;
                for _ in 0..512 {
                    if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
                        break;
                    }
                    if volume.metadata.refused.is_some() && at_refusal.is_none() {
                        at_refusal = Some(submitted(control, Operation::Read).len());
                    }
                    tick(volume, control);
                }
                let refusal = LoadRefusal::Unrestorable;
                assert_eq!(
                    volume.metadata_outcome(),
                    MetadataOutcome::Unloadable(refusal),
                    "{case}"
                );
                let warm = volume.recovery_record().warm;
                let clocked =
                    (cause == Some(Clock)).then_some(ClockReason::Other(ClockOther::BackwardStep));
                assert_eq!((warm.cause, warm.reason), (cause, clocked), "{case}");
                assert_eq!(
                    (warm.unread_units, warm.suffix_missed, warm.installed),
                    (0, 0, 0),
                    "{case}"
                );
                assert_eq!(warm.cold_root, !cold.is_empty(), "{case}");
                assert_eq!(
                    volume.open_reason().to_string(),
                    shown(refusal, cause, clocked),
                    "{case}"
                );
                assert_eq!(volume.readiness(), State::Withheld, "{case}");
                let reads = submitted(control, Operation::Read);
                let starts: Vec<u64> = reads.iter().map(|&(_, start)| start).collect();
                assert_eq!(
                    starts,
                    [&pair[..], cold].concat(),
                    "{case}: the gate's pair, then the cold root reads behind the refusal"
                );
                assert_eq!(
                    at_refusal,
                    (!cold.is_empty()).then_some(pair.len()),
                    "{case}: the conversion refused before the first cold root read"
                );
                assert!(
                    submitted(control, Operation::Write).is_empty(),
                    "{case}: no write"
                );
            },
        );
        assert!(
            *store.borrow() == before,
            "{cause:?}: the media is unchanged"
        );
    }
}

#[test]
fn a_stage_refused_for_memory_records_no_cause_and_overlapping_marks_record_saved() {
    let (store, entries, _) = written(3);
    for untrusted in [false, true] {
        relaunch(&store, whole(&entries), |storage, volume, control| {
            let assumed = volume.metadata.assumed.as_mut().unwrap();
            let payload_units = storage.pool().descriptor().geometry.payload_units();
            let bytes = super::warm_bytes(&assumed.load, payload_units, split(storage), 0).unwrap();
            volume.budget = EngineBudget::new(bytes - 1);
            if untrusted {
                volume.clock = super::super::clock::Clock::new(
                    super::super::super::portable::scripted::ScriptedClock::untrusted(),
                );
            }
            settle(volume, control);
            let refusal = LoadRefusal::Memory;
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Unloadable(refusal),
                "clock untrusted: {untrusted}"
            );
            let warm = volume.recovery_record().warm;
            assert_eq!(
                (warm.cause, warm.reason),
                (None, None),
                "clock untrusted: {untrusted}"
            );
            assert_eq!(volume.open_reason().to_string(), reason(refusal, None));
        });
    }
    let mut planted = entries.clone();
    planted.push(named(&entries[0], 9, 7));
    relaunch(
        &store,
        |storage, _| handed(storage, planted),
        |_, volume, control| {
            settle(volume, control);
            let (refusal, cause) = (LoadRefusal::Overlap, Some(LoadCause::Saved));
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Unloadable(refusal)
            );
            assert_eq!(volume.recovery_record().warm.cause, cause);
            assert_eq!(volume.open_reason().to_string(), reason(refusal, cause));
        },
    );
}

fn uncaused(volume: &TestVolume<'_, '_>, refusal: LoadRefusal) {
    assert_eq!(
        volume.metadata_outcome(),
        MetadataOutcome::Unloadable(refusal)
    );
    assert_eq!(volume.recovery_record().warm.cause, None);
    assert_eq!(volume.open_reason().to_string(), reason(refusal, None));
}

#[test]
fn a_restored_set_past_a_shards_visible_limit_records_no_cause() {
    let (store, entries) = past_a_shard(0);
    relaunch_in(
        wide_spread,
        &store,
        &[],
        |storage, _| handed_by_shard(storage, &entries),
        |_, volume, control| {
            settle(volume, control);
            uncaused(volume, LoadRefusal::Limits);
        },
    );
}

#[test]
fn an_install_past_the_last_insertion_step_records_no_cause() {
    let (store, entries, _) = written(3);
    relaunch(&store, whole(&entries), |storage, volume, control| {
        reach(volume, control, Stage::Install);
        let pool = storage.live_pool().unwrap();
        pool.insert_step
            .store(u64::MAX - 2, std::sync::atomic::Ordering::Relaxed);
        settle(volume, control);
        uncaused(volume, LoadRefusal::Slot);
    });
}

#[test]
fn an_install_onto_a_taken_slot_records_no_cause() {
    let (store, entries, _) = written(3);
    let mut planted = entries.clone();
    let mut twin = named(&entries[0], 9, 0);
    twin.allocation = entries[0].allocation;
    twin.extents = vec![super::ExtentLocator::new(8, 1).unwrap().bits()];
    planted.push(twin);
    relaunch(
        &store,
        |storage, _| handed(storage, planted),
        |storage, volume, control| {
            settle(volume, control);
            assert!(resident(storage) >= 1, "premise: the install ran");
            uncaused(volume, LoadRefusal::Slot);
        },
    );
}

#[test]
fn a_pair_whose_local_deadline_reaches_the_last_second_records_clock() {
    use super::super::super::portable::recovery::{Withheld, recovered_deadline};
    use super::super::super::portable::scripted::TEST_EARLIEST;
    use super::super::super::portable::{Reading, Trust};
    const SECOND: u64 = 1_000_000_000;
    let (store, mut entries, _) = written(1);
    let pair = (TEST_EARLIEST + 10 * SECOND, 20_000);
    (entries[0].deadline_ns, entries[0].lifetime_ms) = pair;
    let reading = Reading {
        earliest: TEST_EARLIEST,
        latest: TEST_EARLIEST + 2_000_000,
        trust: Trust::Trusted,
    };
    let last = u64::from(u32::MAX - 1) * SECOND;
    for (sample, overflows) in [(1, false), (last, true)] {
        let load = entries.clone();
        relaunch(
            &store,
            |storage, _| handed(storage, load),
            |storage, volume, control| {
                storage.platform.ticks(&[Some(sample)]);
                let (root, local) = (storage.clock.encode(), &storage.clock);
                let pure = recovered_deadline(pair, &root, local, &reading, Some(sample));
                let withheld = overflows.then_some(Withheld::Overflow);
                assert_eq!(pure.err(), withheld, "premise: at {sample}");
                settle(volume, control);
                if !overflows {
                    let warm = volume.recovery_record().warm;
                    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
                    assert_eq!((warm.installed, warm.cause), (1, None));
                    return;
                }
                let (refusal, cause) = (LoadRefusal::Unrestorable, Some(LoadCause::Clock));
                assert_eq!(
                    volume.metadata_outcome(),
                    MetadataOutcome::Unloadable(refusal)
                );
                let warm = volume.recovery_record().warm;
                let clocked = Some(ClockReason::Other(ClockOther::Overflow));
                assert_eq!((warm.cause, warm.reason), (cause, clocked));
                assert_eq!(
                    volume.open_reason().to_string(),
                    shown(refusal, cause, clocked)
                );
            },
        );
    }
}

#[test]
#[cfg(not(loom))]
fn a_report_accepted_with_the_loss_latched_on_the_tick_of_the_warm_commit_commits_nothing() {
    use super::super::authority_tests::Clock;
    use super::super::gate_fixture::{arena as reserving_arena, attach_reserving, ticks};
    use super::super::metadata::{Assumed, Phase};
    for latched in [
        Latch::No,
        Latch::AtReport,
        Latch::NoRoom,
        Latch::Refused,
        Latch::AtRefusedReport,
    ] {
        let (_, entries, _) = written(3);
        let storage = narrow();
        let arena = reserving_arena();
        let (mut volume, control, registry) = attach_reserving(
            &storage,
            &arena,
            crate::storage::ServingAuthority::fixture(),
        );
        let time = Rc::new(std::cell::Cell::new(10));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        let load = decoded(&storage, &entries, volume.authority.session().get(), false);
        for _ in 0..16 {
            if !matches!(volume.metadata.phase, Phase::Gate { .. }) {
                break;
            }
            ticks(&mut volume, &control, 1);
        }
        assert_eq!(
            volume.metadata.phase,
            Phase::ProbeA,
            "premise: the gate passed"
        );
        volume.budget = EngineBudget::unlimited();
        volume.metadata.assumed = Some(Box::new(Assumed {
            load,
            coverage: std::sync::Arc::unwrap_or_clone(fenced(&[])),
        }));
        let was = crate::storage::INLINE_RECOVERY.with(|inline| inline.replace(true));
        let mut at_commit = false;
        for _ in 0..64 {
            let stage = volume.metadata.warm.as_ref().map(|warm| warm.stage);
            at_commit = stage == Some(Stage::Commit);
            if at_commit {
                break;
            }
            ticks(&mut volume, &control, 1);
        }
        assert!(
            at_commit,
            "premise: the warm bootstrap reaches its commit: {:?} {:?} {:?} {:?}",
            volume.metadata.phase,
            volume.metadata_outcome(),
            volume.readiness(),
            volume.metadata.warm.as_ref().map(|warm| warm.stage)
        );
        assert_eq!(volume.readiness(), State::Loading, "premise");
        let reports = registry.borrow().log.len();
        let room = match latched {
            Latch::No | Latch::AtReport | Latch::Refused | Latch::AtRefusedReport => {
                time.set(volume.authority.next_report);
                16
            }
            Latch::NoRoom => {
                control.set_gone();
                1
            }
        };
        if latched == Latch::AtReport {
            registry.borrow_mut().gone_at_submit = Some(control.clone());
        }
        let refuses = matches!(latched, Latch::Refused | Latch::AtRefusedReport);
        if refuses {
            use super::super::super::device::RefusalReason;
            registry.borrow_mut().refuse = Some(RefusalReason::QueueFull);
        }
        if latched == Latch::AtRefusedReport {
            registry.borrow_mut().gone_at_refusal = Some(control.clone());
        }
        let refusals = registry.borrow().refusals;
        control.tick(64);
        let _ = volume.poll_storage(0, &mut Vec::with_capacity(room));
        crate::storage::INLINE_RECOVERY.with(|inline| inline.set(was));
        assert_eq!(
            registry.borrow().log.len(),
            reports + usize::from(latched != Latch::NoRoom && !refuses),
            "premise: {latched:?}: the tick submits one Report, or none where no Report is due or the driver refuses it"
        );
        assert_eq!(
            (
                registry.borrow().refusals - refusals,
                registry.borrow().gone_at_refusal.is_none()
            ),
            (usize::from(refuses), true),
            "premise: {latched:?}: the driver refuses one Report for a full queue, and latches the loss in that call where the row asks it"
        );
        let ended = (
            volume.readiness(),
            volume.metadata_outcome(),
            volume.is_lost(),
        );
        let expected = match latched {
            Latch::No | Latch::Refused => (State::Loaded, MetadataOutcome::Open, false),
            Latch::AtReport | Latch::NoRoom | Latch::AtRefusedReport => {
                (State::Withheld, MetadataOutcome::Bootstrapping, true)
            }
        };
        assert_eq!(ended, expected, "{latched:?}");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Latch {
    No,
    AtReport,
    NoRoom,
    Refused,
    AtRefusedReport,
}

#[test]
fn a_restart_value_over_a_device_gone_before_the_gate_step_admits_no_medium() {
    use super::super::gate_fixture::{arena as reserving_arena, attach_reserving};
    for room in [16, 1] {
        let storage = narrow();
        let arena = reserving_arena();
        let mut authority = crate::storage::ServingAuthority::fixture();
        authority.pending_fence = Some(super::super::fence::Fenced::assumed());
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        control.set_gone();
        for _ in 0..8 {
            control.tick(64);
            let _ = volume.poll_storage(0, &mut Vec::with_capacity(room));
        }
        let ended = (
            registry.borrow().admissions.len(),
            volume.readiness(),
            volume.metadata_outcome(),
        );
        assert_eq!(
            ended,
            (0, State::Withheld, MetadataOutcome::Bootstrapping),
            "room for {room} events: (medium admissions, readiness, outcome)"
        );
    }
}

#[test]
fn a_warm_load_s_commit_lists_its_restored_slots_by_place_ahead_of_the_first_request() {
    use super::super::super::place::PlaceLists;
    let (store, entries, _) = written(3);
    relaunch(
        &store,
        |storage, reader| decoded(storage, &entries, reader, false),
        |storage, volume, control| {
            let live = storage.live_pool().unwrap();
            assert_eq!(
                live.place.cursor(),
                0,
                "premise: no slot is listed ahead of the load"
            );
            settle(volume, control);
            assert_eq!(volume.readiness(), State::Loaded);
            let access = live.lock().unwrap();
            assert!(live.place.built(), "the commit lists every slot");
            let listed = live.place.listed();
            let slots = live.records().len();
            assert_eq!(listed, PlaceLists::scanned(live.records(), slots));
            let restored: usize = listed.iter().map(|(_, slots)| slots.len()).sum();
            assert_eq!(
                restored, 3,
                "each restored slot stands in its region's list"
            );
            access.release();
        },
    );
}

#[test]
fn a_warm_load_s_commit_starts_a_sweep_at_the_load_s_clock_and_a_loaded_sweep_replaces_it() {
    use super::super::super::evict::Sweep;
    let (store, entries, _) = written(3);
    relaunch(
        &store,
        |storage, reader| decoded(storage, &entries, reader, false),
        |storage, volume, control| {
            settle(volume, control);
            assert_eq!(volume.readiness(), State::Loaded);
            let live = storage.live_pool().unwrap();
            let start = live.insert_step.load(std::sync::atomic::Ordering::Relaxed);
            assert_eq!(start, 3, "premise: the load stores its last installed step");
            assert_eq!(
                storage.sweep(),
                Sweep { start, victims: 0 },
                "a load with no stored sweep starts one with no victim counted"
            );
            let loaded = Sweep {
                start: 1,
                victims: 2,
            };
            storage.resume_sweep(loaded);
            assert_eq!(storage.sweep(), loaded);
        },
    );
}

/// The hand spares the newest tenth of the members that were published behind a load. Here it clears the marks of the
/// load's oldest 180 of 200 members and meets the 181st, which no reader has read.
#[test]
fn a_load_s_newest_tenth_is_not_spared_and_the_selection_takes_its_oldest_behind_read_members() {
    use super::super::super::budget::WorkBudget;
    use super::super::super::evict::{Commit, OBSERVE_COMMIT};
    thread_local! {
        static CHOSEN: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    }
    fn note(victim: super::super::super::allocation::AllocationId, _: Option<Commit>) {
        CHOSEN.set(Some(victim.slot_index()));
    }
    let (store, entries, aged) = aged();
    relaunch_in(
        many,
        &store,
        &[],
        |storage, _| handed(storage, entries.clone()),
        |storage, volume, control| {
            settle(volume, control);
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            for slot in &aged[..180] {
                let entry = entries.iter().find(|entry| entry.slot() == *slot);
                lookup(&mut reader, &entry.expect("a member's entry").key, 4).unwrap();
            }
            OBSERVE_COMMIT.with(|cell| cell.set(Some(note)));
            let report = storage
                .evict_step(&mut WorkBudget::new(1 << 16), |_, _| true)
                .unwrap();
            OBSERVE_COMMIT.with(|cell| cell.set(None));
            assert_eq!(
                (CHOSEN.get(), report.commit, report.cleared),
                (Some(aged[180]), Some(Commit::History), 180),
                "the fixture's volume holds no open log, so the commit of a restored key refuses: {report:?}"
            );
        },
    );
}

/// The 960-unit payload spans four regions for ordering by place.
fn joined() -> Storage<TestPlatform> {
    let mut config = StorageConfig {
        lease_limit: 16,
        ..storage_config(256)
    };
    config.volume = super::super::test_volume_with(960 * super::super::super::IO_UNIT, 32, 256);
    config.volume.write_join = super::super::super::volume_fixture::BUFFER;
    let storage = storage_from(
        &config,
        &index_config(&[256], (1, 1), 1),
        TestPlatform::heap(PAGE),
    );
    storage.platform.ticks(&[Some(1)]);
    storage
}

fn joined_starts() -> Vec<u64> {
    let low = (0..50).map(|k| 2 * k);
    let high = (0..28).map(|k| 200 + 2 * k);
    low.chain(high)
        .chain((0..88).map(|k| 256 + 8 * k))
        .collect()
}

fn joined_start(slot: usize) -> u64 {
    let starts = joined_starts();
    starts[slot * 37 % starts.len()]
}

fn joined_entries() -> Vec<CaptureEntry> {
    use super::super::super::extent::ExtentLocator;
    let (_, template, _) = written(1);
    let entry = |slot: usize| CaptureEntry {
        key: key(slot as u8 + 1),
        allocation: (slot as u64) << 32 | 1,
        extents: vec![ExtentLocator::new(joined_start(slot), 1).unwrap().bits()],
        ..template[0].clone()
    };
    (0..joined_starts().len()).map(entry).collect()
}

fn listed(storage: &Storage<TestPlatform>) -> Vec<usize> {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut members = access.tables().queue().members();
    access.release();
    members.reverse();
    members
}

/// 200 entries of [`many`]'s storage, each of another reading, in an order that neither the slots nor the entries have,
/// and their slots from the oldest on.
fn aged() -> (Media, Vec<CaptureEntry>, Vec<usize>) {
    let (store, mut entries, _) = written_in(many, 200);
    for (at, entry) in entries.iter_mut().enumerate() {
        entry.allocation = (at as u64 * 37 % 512) << 32 | 1;
        entry.deadline_ns -= at as u64 * 73 % 200 * 1_000_000;
    }
    entries.sort_by_key(CaptureEntry::slot);
    let mut aged: Vec<_> = (entries.iter())
        .map(|entry| (entry.deadline_ns, entry.slot()))
        .collect();
    aged.sort_unstable();
    (
        store,
        entries,
        aged.into_iter().map(|(_, slot)| slot).collect(),
    )
}

/// The commit leaves the oldest member at the tail and each member the step of its rank, over the lanes and the ticks of
/// the installs. A capture behind it copies the rows as they were loaded, and a load of those ends in the same order.
#[test]
fn a_warm_load_links_its_members_by_reading_and_so_does_the_load_of_what_it_captures() {
    let (store, entries, aged) = aged();
    let row = |entry: &CaptureEntry| {
        (
            entry.key,
            entry.allocation,
            entry.deadline_ns,
            entry.lifetime_ms,
        )
    };
    let mut rows = entries.clone();
    for load in 1..=2 {
        rows = relaunch_in(
            many,
            &store,
            &[],
            |storage, _| handed(storage, rows),
            |storage, volume, control| {
                settle(volume, control);
                live(storage, volume);
                assert_eq!(listed(storage), aged, "load {load}: from the tail on");
                let ranks = steps(storage, aged.iter().copied())
                    .into_iter()
                    .map(|(_, step)| step);
                assert_eq!(ranks.collect::<Vec<_>>(), (1..=200).collect::<Vec<_>>());
                storage.start_capture(1024, true, 1024).unwrap();
                drain(storage)
            },
        );
        assert_eq!(
            rows.iter().map(row).collect::<Vec<_>>(),
            entries.iter().map(row).collect::<Vec<_>>(),
            "load {load} writes no row"
        );
    }
}

/// 200 entries of twenty readings, whose slots and places run apart, and their slots by age and by place inside an age.
fn aged_in_twenty() -> (Media, Vec<CaptureEntry>, Vec<usize>) {
    use super::super::super::extent::ExtentLocator;
    let (store, mut entries, _) = written_in(many, 200);
    for (at, entry) in entries.iter_mut().enumerate() {
        entry.allocation = (at as u64 * 37 % 512) << 32 | 1;
        entry.deadline_ns -= at as u64 % 20 * 1_000_000;
    }
    let mut wanted: Vec<(u64, u64, usize)> = (entries.iter())
        .map(|entry| {
            let place = ExtentLocator::from_bits(entry.extents[0]).start_unit();
            (entry.deadline_ns, place, entry.slot())
        })
        .collect();
    wanted.sort_unstable();
    let wanted = wanted.into_iter().map(|(.., slot)| slot).collect();
    (store, entries, wanted)
}

/// The older reading leaves the tail first, and the members of one reading leave it by their places, so what the hand
/// returns adjoins. The parts take several steps, and a step whose worker the system refuses to start ends as another.
#[test]
fn a_warm_load_orders_the_members_of_one_age_by_place() {
    let (store, entries, wanted) = aged_in_twenty();
    for refused in [false, true] {
        let list = relaunch_in(
            many,
            &store,
            &[],
            |storage, _| handed(storage, entries.clone()),
            |storage, volume, control| {
                reach(volume, control, Stage::Order);
                assert_ne!(
                    listed(storage),
                    wanted,
                    "premise: a first step orders some parts"
                );
                super::SPAWN_REFUSED.with(|flag| flag.set(refused));
                while stage(volume) == Some(Stage::Order) {
                    tick(volume, control);
                }
                super::SPAWN_REFUSED.with(|flag| flag.set(false));
                settle(volume, control);
                live(storage, volume);
                listed(storage)
            },
        );
        assert_eq!(list, wanted, "refused {refused}: from the tail on");
    }
}

/// A stop asked inside a step is read by the tick behind it: that tick strings no part, and the list is whole.
#[test]
fn a_withdrawal_between_two_steps_of_the_order_in_parts_ends_withheld_over_a_whole_list() {
    let (store, entries, wanted) = aged_in_twenty();
    relaunch_in(
        many,
        &store,
        &[],
        |storage, _| handed(storage, entries),
        |storage, volume, control| {
            reach(volume, control, Stage::Order);
            let before = listed(storage);
            assert_ne!(before, wanted, "premise: parts are left to order");
            assert_eq!(storage.withdraw(), State::Withheld);
            tick(volume, control);
            assert_eq!(volume.readiness(), State::Withheld);
            assert_ne!(stage(volume), Some(Stage::Publish));
            assert_eq!(listed(storage), before);
            assert_eq!(before.len(), 200, "every member is linked");
            assert_eq!(writes(control), 0);
        },
    );
}

fn joined_order() -> Vec<u64> {
    let starts = joined_starts();
    starts[50..].iter().chain(&starts[..50]).copied().collect()
}

#[test]
fn the_tick_that_installs_the_last_entry_of_a_volume_of_one_place_keeps_the_lanes_order() {
    let entries = joined_entries();
    relaunch_in(
        joined,
        &media(MEDIA),
        &[],
        |storage, _| handed_by_shard(storage, &entries),
        |storage, volume, control| {
            reach(volume, control, Stage::Install);
            for _ in 0..8 {
                assert_eq!(stage(volume), Some(Stage::Install));
                tick(volume, control);
            }
            assert_ne!(
                stage(volume),
                Some(Stage::Install),
                "eight ticks install the 128 slots of the first lane, 16 a tick"
            );
            let lanes = |tick: usize| {
                (16 * tick..16 * tick + 16).chain(128 + 16 * tick..(144 + 16 * tick).min(166))
            };
            let by_lane: Vec<usize> = (0..8).flat_map(lanes).collect();
            assert_eq!(
                listed(storage),
                by_lane,
                "the list from its tail behind the last install tick: each tick's slots of lane 0, then of lane 1"
            );
            settle(volume, control);
            assert_eq!(volume.readiness(), State::Loaded);
            let starts: Vec<u64> = listed(storage).into_iter().map(joined_start).collect();
            assert_eq!(
                starts,
                joined_order(),
                "the list from its tail at the commit: the starts from the cursor at 99 on"
            );
        },
    );
}

#[test]
fn the_order_by_place_of_a_warm_load_takes_four_ticks_over_166_members_and_each_ends_with_every_member_linked()
 {
    use super::super::super::place::PlaceLists;
    let entries = joined_entries();
    relaunch_in(
        joined,
        &media(MEDIA),
        &[],
        |storage, _| handed_by_shard(storage, &entries),
        |storage, volume, control| {
            reach(volume, control, Stage::Order);
            let live = storage.live_pool().unwrap();
            let mut access = live.lock().unwrap();
            let cursor = access.tables().extents().cursor();
            access.release();
            assert_eq!(
                cursor,
                Some(99),
                "premise: the cursor stands at the longest free run, units 99 to 199"
            );
            let before = listed(storage);
            tick(volume, control);
            assert!(live.place.built(), "the first tick lists every slot");
            assert_eq!(
                live.place.listed(),
                PlaceLists::scanned(live.records(), 256)
            );
            assert_eq!(listed(storage), before, "the first tick moves no member");
            let order = joined_order();
            let moved_behind_each_tick = [28 + 32, 28 + 32 + 32, 28 + 32 + 32 + 24 + 50];
            for moved in moved_behind_each_tick {
                assert_eq!(stage(volume), Some(Stage::Order));
                tick(volume, control);
                let list = listed(storage);
                assert_eq!(list.len(), 166, "{moved} moved: every member is linked");
                let newest: Vec<u64> = (list[166 - moved..].iter())
                    .map(|&slot| joined_start(slot))
                    .collect();
                assert_eq!(
                    newest,
                    order[..moved],
                    "{moved} moved: the moved members stand at the head by place"
                );
                let rest: Vec<usize> = (before.iter().copied())
                    .filter(|slot| list[..166 - moved].contains(slot))
                    .collect();
                assert_eq!(
                    list[..166 - moved],
                    rest,
                    "{moved} moved: the others keep their order"
                );
            }
            assert_eq!(stage(volume), Some(Stage::Publish));
        },
    );
}

#[test]
fn a_warm_load_whose_lists_by_place_the_allocator_refuses_ends_unloadable_for_memory() {
    use super::super::super::place::REFUSED;
    let entries = joined_entries();
    REFUSED.with(|refused| refused.set(true));
    let ended = relaunch_in(
        joined,
        &media(MEDIA),
        &[],
        |storage, _| handed_by_shard(storage, &entries),
        |storage, volume, control| {
            reach(volume, control, Stage::Order);
            tick(volume, control);
            (
                volume.metadata_outcome(),
                volume.readiness(),
                resident(storage),
                writes(control),
            )
        },
    );
    REFUSED.with(|refused| refused.set(false));
    let refused = MetadataOutcome::Unloadable(LoadRefusal::Memory);
    assert_eq!(
        ended,
        (refused, State::Withheld, 166, 0),
        "(outcome, readiness, resident slots, device writes)"
    );
}
