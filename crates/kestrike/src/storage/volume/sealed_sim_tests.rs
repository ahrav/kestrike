//! The simulated disk models torn writes of a sealed 4096-byte metadata block by mixing old, new and garbage contents across eight 512-byte sectors.

use super::super::checkpoint::{PossiblyNamed, StagedCheckpoint};
use super::super::device::landing_cover::{self, Class, pair_cover};
use super::super::device::sim::{Event, Fault, Media, SimControl, media};
use super::super::device::{
    BlockWrite, CommandToken, DeviceStatus, Operation, PersistenceProfile, SECTOR,
};
use super::super::owner_fixture::{CHUNK_LEN, FIXTURE, PREFIX_UNITS, arena, storage_prefixed_as};
use super::super::publication_tests::publish;
use super::super::publish_tests::key;
use super::super::readiness::State;
use super::super::record::Crc32c;
use super::super::recovery::delta::{Block, BlockHole, open};
use super::super::recovery::sealed_tests::{slot_images, unit_read};
use super::super::recovery::{
    Area, AreaRefusal, FormatId, Layout, MetadataOutcome, Probe, Root, Slot, TileRefusal,
    Undecodable, encode_in, probe, session_at,
};
use super::super::store_tests::shard;
use super::super::volume_fixture::{
    BUFFER, MEDIA, OneBlock, arena_with, attach_under, bootstrap, decoded_roots, facts,
    fixture_format, root_generations,
};
use super::super::{IO_UNIT, ServingAuthority};
use super::AttachError;
use super::bootstrap_tests::{
    FORMAT, LAYOUT, arena as root_arena, arena_maintaining, attach, generations, hold_new, over,
    place, read_starts, run, submitted, tick,
};
use super::metadata::scan_step;
use super::suffix_rewrite_tests::{DELTA, LSN, delta_writes};
use super::volume_tests::storage as plain;
use super::warm::sim_tests::{
    first_write, predecessor_session, prefix, storage as suffix_storage, tenure,
};
use crate::failover::records::{Layout as Slots, ROOT_UNITS, UNIT_ENTRIES};

const SEEDS: [u64; 18] = [
    1,
    2,
    3,
    5,
    8,
    13,
    21,
    34,
    0x9E37_79B9_7F4A_7C15,
    0xD1B5_4A32_D192_ED03,
    0x5EA1_ED00,
    0xFFFF_FFFF_FFFF_FFFF,
    144,
    233,
    377,
    610,
    3775,
    7173,
];

const SLOTS: Slots = Slots {
    units: PREFIX_UNITS,
    slots: 3,
    slot_units: 2,
    entries: UNIT_ENTRIES as u32,
};

const SLOT_ZERO_FIRST_UNIT: u64 = ROOT_UNITS + 1;

fn sealed_area_of(units: u64) -> Area {
    use super::super::device::identify_fixture::{NVME_CD01, facts as captured};
    let profile = PersistenceProfile::derive(&captured(NVME_CD01)).expect("the capture derives");
    Area::new(profile, units, BlockWrite::Sealed).expect("sealed")
}

pub(super) fn sectored(units: u64, format: FormatId, root: &Root, slot: Slot) -> Vec<u8> {
    let mut block = vec![0; 4096];
    let area = sealed_area_of(units);
    encode_in(Crc32c::detect(), &area, format, root, slot, &mut block);
    block
}

pub(super) fn place_sectored(store: &Media, format: FormatId, root: &Root, slot: Slot) {
    place_sectored_over(store, LAYOUT.metadata_units, format, root, slot);
}

pub(super) fn place_sectored_over(
    store: &Media,
    units: u64,
    format: FormatId,
    root: &Root,
    slot: Slot,
) {
    let block = sectored(units, format, root, slot);
    let at = slot.block() as usize * 4096;
    store.borrow_mut()[at..at + 4096].copy_from_slice(&block);
}

pub(super) fn block_at(store: &Media, start: u64) -> Vec<u8> {
    store.borrow()[start as usize..start as usize + IO_UNIT].to_vec()
}

/// How a held write of one 4096-byte block lands: by the device's draw over a seed, or by a row of one class a
/// 512-byte sector.
#[derive(Debug, Clone, Copy)]
enum Landing<'r> {
    Seeded(u64),
    Row(&'r [Class]),
}

fn land(control: &SimControl, token: CommandToken, start: u64, landing: Landing<'_>) -> Vec<u8> {
    let seed = match landing {
        Landing::Seeded(seed) => seed,
        Landing::Row(row) => {
            return landing_cover::land(control, token, start as usize, row, SECTOR);
        }
    };
    let new = control
        .submitted(token)
        .expect("the write is pending with its bytes");
    control.fault(token, Fault::UnqualifiedLanding { seed });
    control.release(token);
    new
}

fn landed(control: &SimControl, token: CommandToken, landing: Landing<'_>) -> Result<(), String> {
    let event = match landing {
        Landing::Seeded(seed) => Event::Landed { token, seed },
        Landing::Row(_) => Event::Lost(token),
    };
    match control.events().contains(&event) {
        true => Ok(()),
        false => Err("the device logged no landing of the held write".into()),
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Seen {
    old: u32,
    new: u32,
    row: u32,
}

impl Seen {
    fn count(
        &mut self,
        bytes: &[u8],
        (old, old_decodes): (&[u8], bool),
        new: &[u8],
        whole: bool,
    ) -> Result<(), String> {
        match (whole, bytes == new, bytes == old) {
            (true, true, _) => self.new += 1,
            (whole, false, true) if whole == old_decodes => self.old += 1,
            (false, false, false) => self.row += 1,
            other => return Err(format!("a decode that matches no image: {other:?}")),
        }
        Ok(())
    }
}

fn root_landing(landing: Landing<'_>, second: bool, seen: &mut Seen) -> Result<(), String> {
    let store = media(MEDIA);
    let reset = |generation| {
        Root::reset(
            generation,
            crate::storage::TEST_CLOCK.encode(),
            crate::storage::TEST_FEED.encode(),
        )
    };
    place_sectored(&store, FORMAT, &reset(5), Slot::A);
    place_sectored(&store, FORMAT, &reset(4), Slot::B);
    let (arena, storage) = (root_arena(), plain(2));
    let (disk, control) = over(&store);
    let expected = crate::storage::upcoming_session();
    let mut volume = attach(&storage, &arena, disk);
    let mut written = 0;
    let mut held = Vec::new();
    for _ in 0..32 {
        held.extend(hold_new(&control, &mut written));
        match (second, &held[..]) {
            (false, [_]) | (true, [_, _]) => break,
            (true, [(first, _)]) => control.release(*first),
            _ => {}
        }
        tick(&mut volume, &control);
    }
    let &(token, start) = held.last().ok_or("no RESET write was submitted")?;
    let slot = if second { Slot::A } else { Slot::B };
    if start != slot.block() * 4096 {
        return Err(format!("the RESET write went to byte {start}"));
    }
    let old = block_at(&store, start);
    let new = land(&control, token, start, landing);
    for _ in 0..4 {
        tick(&mut volume, &control);
    }
    if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
        return Err(format!(
            "the landing ended the bootstrap {:?}",
            volume.metadata_outcome()
        ));
    }
    landed(&control, token, landing)?;
    drop(volume);
    let profile = PersistenceProfile::derive(&facts(BUFFER)).expect("the facts derive");
    let area = Area::new(profile, LAYOUT.metadata_units, BlockWrite::Sealed).expect("sealed");
    let bytes = block_at(&store, start);
    let whole = match probe(Crc32c::detect(), &area, &bytes, slot, true) {
        Probe::Decoded(Ok(_)) => true,
        Probe::Decoded(Err(Undecodable::Invalid)) => false,
        other => return Err(format!("the slot reads {other:?}")),
    };
    seen.count(&bytes, (&old, true), &new, whole)?;
    let other = generations(&store)[slot.other().block() as usize];
    let kept = if second { expected } else { 5 };
    if other != Some(kept) {
        return Err(format!(
            "the slot the landing did not write holds {other:?}"
        ));
    }
    let (arena, storage) = (arena_maintaining(1, 4096), plain(2));
    let (disk, control) = over(&store);
    let mut volume = attach(&storage, &arena, disk);
    match run(&mut volume, &control) {
        MetadataOutcome::Open => Ok(()),
        other => Err(format!("the next attach ended {other:?} with no format")),
    }
}

fn unit_landing(landing: Landing<'_>, unit: usize, seen: &mut Seen) -> Result<(), String> {
    let store = media(MEDIA);
    let images = slot_images();
    let tenure = session_at(3, 1);
    let held = tenure.get();
    let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
    let buffers = arena(16);
    let authority = ServingAuthority::fixture_under(tenure).laid_out(SLOTS);
    let (mut volume, control) = attach_under(&storage, &buffers, &store, authority)
        .map_err(|refused| format!("the sealed attach refused {refused:?}"))?;
    bootstrap(&mut volume, &control);
    let checkpoint = super::super::recovery::checkpoint_tests::checkpoint(images[1].0);
    if checkpoint.session != held {
        return Err("the stage's session differs from the session its units encode".into());
    }
    let mut possible = PossiblyNamed::new((checkpoint.shard, held), SLOTS, None);
    let mut stage =
        StagedCheckpoint::reserved_at(&mut possible, checkpoint, 0, images[1].1.clone());
    let mut written = hold_new(&control, &mut 0).len();
    let mut landed = None;
    for at in 0..=unit {
        volume
            .stage_unit_write(&possible, &mut stage, at as u32)
            .map_err(|refused| format!("unit {at} did not stage: {refused:?}"))?;
        let mut write = None;
        for _ in 0..32 {
            if let [found] = hold_new(&control, &mut written)[..] {
                write = Some(found);
                break;
            }
            tick(&mut volume, &control);
        }
        let (token, start) = write.ok_or(format!("unit {at}'s write was not submitted"))?;
        if at < unit {
            control.release(token);
            let done = (0..64).find_map(|_| {
                tick(&mut volume, &control);
                volume.take_unit()
            });
            if done
                != Some(super::checkpoint::UnitDone::Written {
                    slot: 0,
                    unit: at as u32,
                    count: 1,
                })
            {
                return Err(format!("unit {at} ended {done:?}"));
            }
            continue;
        }
        let old = &images[0].1[unit][..];
        store.borrow_mut()[start as usize..start as usize + IO_UNIT].copy_from_slice(old);
        let expected = (SLOT_ZERO_FIRST_UNIT + at as u64) * IO_UNIT as u64;
        if start != expected {
            return Err(format!("unit {at}'s write went to byte {start}"));
        }
        let new = land(&control, token, start, landing);
        for _ in 0..4 {
            tick(&mut volume, &control);
        }
        self::landed(&control, token, landing)?;
        landed = Some((start, new));
    }
    drop(volume);
    let (start, new) = landed.expect("the loop lands the unit");
    let bytes = block_at(&store, start);
    let admitted = [
        unit_read(&bytes, unit, &images[0])?,
        unit_read(&bytes, unit, &images[1])?,
    ];
    seen.count(
        &bytes,
        (&images[0].1[unit][..], true),
        &new,
        admitted.contains(&true),
    )?;
    if root_generations(&store, 4096) != [Some(held); 2] {
        return Err("the landing on a checkpoint unit changed a root".into());
    }
    let next = ServingAuthority::fixture_under(session_at(3, 2));
    let (storage, buffers) = (storage_prefixed_as(FIXTURE, CHUNK_LEN), arena(16));
    let (mut volume, control) = attach_under(&storage, &buffers, &store, next)
        .map_err(|refused| format!("the next attach refused {refused:?}"))?;
    reopened(&mut volume, &control)
}

fn reopened(
    volume: &mut super::super::volume_fixture::TestVolume<'_, '_>,
    control: &SimControl,
) -> Result<(), String> {
    match run(volume, control) {
        MetadataOutcome::Open => Ok(()),
        other => Err(format!("the next attach ended {other:?} with no format")),
    }
}

fn delta_landing(landing: Landing<'_>, seen: &mut Seen) -> Result<(), String> {
    let storage = suffix_storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).expect("the fill publishes"));
    let token = first_write(&mut dev, LSN).ok_or("the block of LSN 0 was not submitted")?;
    let went = (delta_writes(&dev.control).into_iter())
        .find_map(|(write, unit)| (write == token).then_some(unit));
    let unit = DELTA + LSN;
    if went != Some(unit) {
        return Err(format!(
            "the block of LSN 0 went to {went:?}, its unit of the delta region or none"
        ));
    }
    let start = unit * IO_UNIT as u64;
    let store = dev.control.shared_media();
    let old = block_at(&store, start);
    if old.iter().any(|&byte| byte != 0) {
        return Err("the delta block's unit holds bytes ahead of its first write".into());
    }
    dev.control.hold(token);
    let new = land(&dev.control, token, start, landing);
    for _ in 0..4 {
        tick(&mut dev.volume, &dev.control);
    }
    landed(&dev.control, token, landing)?;
    drop(dev);
    let bytes = block_at(&store, start);
    let expected = Block {
        shard: shard(),
        session: predecessor_session().get(),
        lsn: LSN,
    };
    let mut read = bytes.clone();
    let whole = match open(
        Crc32c::detect(),
        BlockWrite::Sealed,
        expected,
        expected.session,
        &mut read,
        Vec::new(),
    ) {
        Ok(_) => true,
        Err(BlockHole::Header(_) | BlockHole::Chunk) => false,
        Err(other) => return Err(format!("the block reads {other:?}")),
    };
    seen.count(&bytes, (&old, false), &new, whole)?;
    let roots = Layout {
        unit: 4096,
        metadata_units: prefix(),
    };
    let held = decoded_roots(&store, roots).map(|root| root.map(|(_, root)| root.generation));
    if held != [Some(predecessor_session().get()); 2] {
        return Err(format!(
            "the landing on a delta block left the roots {held:?}"
        ));
    }
    let (storage, buffers) = (suffix_storage(1), arena_with(4, 9));
    let next = ServingAuthority::fixture_under(session_at(3, 4));
    let (mut volume, control) = attach_under(&storage, &buffers, &store, next)
        .map_err(|refused| format!("the next attach refused {refused:?}"))?;
    reopened(&mut volume, &control)
}

/// Lands a root write of each slot, a write of each of two checkpoint units and a delta block's write under each of
/// `landings`, each on a fresh device, and returns what the roots, the units and the blocks then read. Each landing
/// leaves the attach bootstrapping or its tenure open, and the next attach opens.
fn sealed_landings(landings: &[Landing<'_>]) -> [Seen; 3] {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (mut roots, mut units, mut blocks) = (Seen::default(), Seen::default(), Seen::default());
    for &landing in landings {
        for second in [false, true] {
            root_landing(landing, second, &mut roots)
                .unwrap_or_else(|failed| panic!("{landing:x?}, root write {second}: {failed}"));
        }
        for unit in 0..2 {
            unit_landing(landing, unit, &mut units)
                .unwrap_or_else(|failed| panic!("{landing:x?}, checkpoint unit {unit}: {failed}"));
        }
        delta_landing(landing, &mut blocks)
            .unwrap_or_else(|failed| panic!("{landing:x?}, delta block: {failed}"));
    }
    let count = landings.len() as u32;
    assert_eq!(roots.old + roots.new + roots.row, 2 * count);
    assert_eq!(units.old + units.new + units.row, 2 * count);
    assert_eq!(blocks.old + blocks.new + blocks.row, count);
    [roots, units, blocks]
}

#[test]
fn after_each_seeded_landing_of_a_sealed_block_the_attach_opens_and_the_block_reads_old_new_or_its_row()
 {
    let seeded: Vec<Landing<'_>> = SEEDS.iter().map(|&seed| Landing::Seeded(seed)).collect();
    let [roots, units, blocks] = sealed_landings(&seeded);
    for (seen, kind) in [(&roots, "root"), (&units, "unit"), (&blocks, "block")] {
        assert!(seen.row > 0, "{kind}: some landing is torn: {seen:?}");
        assert!(seen.new > 0, "{kind}: some landing is whole: {seen:?}");
        assert!(
            seen.old > 0,
            "{kind}: some landing leaves the old image: {seen:?}"
        );
    }
    println!("landings: roots {roots:?}, units {units:?}, blocks {blocks:?}");
}

/// The rows of a pair cover give every two of a block's eight sectors each pair of old, new and garbage; the seeds of
/// the case above give the pairs that their draws hold. One row keeps the old image and one lands the block whole
/// (WHOLE-ROWS of `landing_cover`). Every other row mixes the classes, so the block reads its row.
#[test]
fn after_each_landing_of_a_pair_cover_of_a_sealed_blocks_sectors_the_attach_opens_and_the_block_reads_old_new_or_its_row()
 {
    let rows = pair_cover(IO_UNIT / SECTOR);
    let landings: Vec<Landing<'_>> = rows.iter().map(|row| Landing::Row(row)).collect();
    let torn = rows.len() as u32 - 2;
    let seen = |writes: u32| Seen {
        old: writes,
        new: writes,
        row: writes * torn,
    };
    assert_eq!(sealed_landings(&landings), [seen(2), seen(2), seen(1)]);
}

#[test]
fn the_one_block_facts_under_the_atomic_verdict_refuse_unit_below_io_unit() {
    let _facts = OneBlock::hold(BlockWrite::Atomic);
    let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
    let buffers = arena(16);
    let refused = attach_under(
        &storage,
        &buffers,
        &media(MEDIA),
        ServingAuthority::fixture_under(session_at(1, 2)),
    )
    .err();
    assert_eq!(
        refused,
        Some(AttachError::Metadata(AreaRefusal::Layout {
            refusal: TileRefusal::UnitBelowIoUnit,
            unit: 512,
        }))
    );
}

pub(super) fn constructed(store: &Media, slot: Slot, edit: impl Fn(&mut [u8]), whole: bool) {
    constructed_as(BlockWrite::Sealed, store, slot, edit, whole);
}

pub(super) fn constructed_as(
    write: BlockWrite,
    store: &Media,
    slot: Slot,
    edit: impl Fn(&mut [u8]),
    whole: bool,
) {
    let root = Root::reset(
        3,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    match write {
        BlockWrite::Sealed => place_sectored(store, FORMAT, &root, slot),
        BlockWrite::Atomic => place(store, LAYOUT, FORMAT, &root, slot),
    }
    let at = slot.block() as usize * 4096;
    let block = &mut store.borrow_mut()[at..at + 4096];
    edit(block);
    if whole {
        super::super::recovery::sealed_tests::reseal(block);
    }
}

pub(super) fn another_version(block: &mut [u8]) {
    block[8..10].copy_from_slice(&0x8003u16.to_le_bytes());
}

fn another_layout(block: &mut [u8]) {
    block[16..24].copy_from_slice(&8u64.to_le_bytes());
}

pub(super) fn cold(store: &Media) -> (MetadataOutcome, usize) {
    let (outcome, writes, _) = cold_faulting(store, None);
    (outcome, writes)
}

pub(super) fn cold_faulting(
    store: &Media,
    fault: Option<(usize, Fault)>,
) -> (MetadataOutcome, usize, Vec<u64>) {
    cold_on(&plain(2), over(store), fault)
}

/// A cold attach gets at most `ROUNDS` ticks to reach an outcome.
pub(super) const ROUNDS: usize = 512;

/// Attaches cold and polls until the bootstrap leaves `Bootstrapping` or `ROUNDS` polls pass. A `fault` of `(nth, fault)`
/// lands on the read at zero-based index `nth` once the device accepts that read. A poll that ends the bootstrap in a
/// refusal must leave admission closed and readiness `Withheld`; the helper checks both before it makes a format request
/// and eight further polls. Returns the outcome with the device's write count and read starts, both read last.
pub(super) fn cold_on(
    storage: &super::super::owner::Storage<super::super::test_platform::TestPlatform>,
    (disk, control): (super::super::device::sim::SimDisk, SimControl),
    fault: Option<(usize, Fault)>,
) -> (MetadataOutcome, usize, Vec<u64>) {
    let arena = root_arena();
    let mut volume = attach(storage, &arena, disk);
    let mut faulted = false;
    for _ in 0..ROUNDS {
        if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        let reads = submitted(&control, Operation::Read);
        if let Some((nth, fault)) = fault
            && !faulted
            && let Some(&(token, _)) = reads.get(nth)
        {
            control.fault(token, fault);
            faulted = true;
        }
        tick(&mut volume, &control);
    }
    let outcome = volume.metadata_outcome();
    refused_ending(storage, &volume, outcome, &fault);
    if !matches!(
        outcome,
        MetadataOutcome::Open | MetadataOutcome::Unformatted
    ) {
        assert_eq!(
            volume.format_from(fixture_format),
            Err(outcome),
            "a refused bootstrap refuses a format"
        );
        for _ in 0..8 {
            tick(&mut volume, &control);
        }
    }
    assert_eq!(
        volume.report().metadata_refused,
        0,
        "the device refuses no command the bootstrap stages"
    );
    (
        outcome,
        super::bootstrap_tests::writes(&control).len(),
        read_starts(&control),
    )
}

/// The poll that ends a bootstrap in a refusal must close `storage`'s admission and leave `volume.readiness()` at
/// `State::Withheld`.
fn refused_ending(
    storage: &super::super::owner::Storage<super::super::test_platform::TestPlatform>,
    volume: &super::super::volume_fixture::TestVolume<'_, '_>,
    outcome: MetadataOutcome,
    case: &dyn std::fmt::Debug,
) {
    if matches!(
        outcome,
        MetadataOutcome::Open | MetadataOutcome::Unformatted | MetadataOutcome::Bootstrapping
    ) {
        return;
    }
    assert!(
        storage.is_closed(),
        "a refused bootstrap closes admission in the call that ends it: {outcome:?} under {case:?}"
    );
    assert_eq!(
        volume.readiness(),
        State::Withheld,
        "a refused bootstrap withholds readiness in the call that ends it: {outcome:?} under {case:?}"
    );
}

#[test]
fn a_torn_sealed_root_of_another_version_or_layout_recovers_and_a_whole_one_refuses_with_no_write()
{
    type Edit = fn(&mut [u8]);
    let edits: [(Edit, MetadataOutcome, MetadataOutcome); 2] = [
        (
            another_version,
            MetadataOutcome::Unsupported {
                slot: Slot::A,
                version: 0x8003,
            },
            MetadataOutcome::ForeignFormat {
                slot: Slot::A,
                version: 0x8003,
            },
        ),
        (
            another_layout,
            MetadataOutcome::FormatMismatch,
            MetadataOutcome::FormatMismatch,
        ),
    ];
    for (edit, beside_valid, alone) in edits {
        for write in [BlockWrite::Sealed, BlockWrite::Atomic] {
            let valid = |store: &Media| constructed_as(write, store, Slot::B, |_| {}, false);
            let _facts = OneBlock::hold(BlockWrite::Sealed);
            let store = media(MEDIA);
            constructed_as(write, &store, Slot::A, edit, false);
            valid(&store);
            assert_eq!(
                cold(&store),
                (MetadataOutcome::Open, 2),
                "a torn root recovers"
            );
            let store = media(MEDIA);
            constructed_as(write, &store, Slot::A, edit, false);
            constructed_as(write, &store, Slot::B, edit, false);
            assert_eq!(
                cold(&store),
                (MetadataOutcome::Unformatted, 0),
                "two torn roots"
            );
            let store = media(MEDIA);
            constructed_as(write, &store, Slot::A, edit, true);
            valid(&store);
            assert_eq!(
                cold(&store),
                (beside_valid, 0),
                "a whole root beside a valid one"
            );
            let store = media(MEDIA);
            constructed_as(write, &store, Slot::A, edit, true);
            assert_eq!(cold(&store), (alone, 0), "a whole root alone");
        }
        let store = media(MEDIA);
        constructed_as(BlockWrite::Atomic, &store, Slot::A, edit, false);
        constructed_as(BlockWrite::Atomic, &store, Slot::B, |_| {}, false);
        let atomic = match beside_valid {
            MetadataOutcome::FormatMismatch => beside_valid,
            _ => MetadataOutcome::Unsupported {
                slot: Slot::A,
                version: 0x8003,
            },
        };
        assert_eq!(
            cold(&store),
            (atomic, 0),
            "an atomic area keeps its refusal"
        );
    }
}

fn derived_layout(unit: u32) -> Layout {
    use super::super::device::identify_fixture::{EBS, Fields, facts};
    let blocks = u16::try_from(unit / 512 - 1).expect("a unit of at most 32 MiB");
    let fields = Fields {
        vendor: Some((blocks, blocks, u32::from(blocks))),
        nawupf: blocks,
        nabspf: blocks,
        ..EBS
    };
    let profile = PersistenceProfile::derive(&facts(fields)).expect("the vendor triple derives");
    assert_eq!(profile.unit() * 512, u64::from(unit), "the derived unit");
    let units = if unit == 12_288 { 18 } else { 16 };
    let area = Area::new(profile, units, BlockWrite::Atomic).expect("the area admits the prefix");
    assert_eq!(area.layout().unit, unit);
    area.layout()
}

pub(crate) fn wide_root(unit: u32, other_version: bool, slot: Slot) -> Vec<u8> {
    let wide = derived_layout(unit);
    let mut block = vec![0; unit as usize];
    super::super::recovery::encode(
        Crc32c::detect(),
        wide,
        FORMAT,
        &Root::reset(
            3,
            crate::storage::TEST_CLOCK.encode(),
            crate::storage::TEST_FEED.encode(),
        ),
        slot,
        &mut block,
    );
    if other_version {
        another_version(&mut block);
        super::super::recovery::sealed_tests::reseal(&mut block);
    }
    block
}

pub(super) fn planted(at: usize, block: &[u8]) -> Media {
    let store = media(MEDIA);
    store.borrow_mut()[at..at + block.len()].copy_from_slice(block);
    store
}

pub(super) const CANDIDATES: [u64; 3] = [8192, 12_288, 16_384];

pub(super) fn read_twice<T: Copy + PartialEq>(first: &[T], rooted: &[T]) -> Vec<T> {
    let once = |read: &&T| {
        first.iter().filter(|other| other == read).count() == 1 && !rooted.contains(read)
    };
    let again = first.iter().filter(once);
    first.iter().chain(again).copied().collect()
}

pub(super) fn refusals(other_version: bool, slot: Slot) -> MetadataOutcome {
    match other_version {
        false => MetadataOutcome::FormatMismatch,
        true => MetadataOutcome::ForeignFormat {
            slot,
            version: 0x8003,
        },
    }
}

/// Each fault fails one root read. The third reports a kernel count of 512 bytes and moves none; every read these cases
/// fault is longer than 512 bytes, so the count classifies as short. `Fault::Short` counts whole 4,096-byte units, so
/// the 512-byte case uses `Fault::Status`.
pub(super) const FAILS: [Fault; 3] = [
    Fault::Status(DeviceStatus::Kernel(-5)),
    Fault::Short { units: 0 },
    Fault::Status(DeviceStatus::Kernel(512)),
];

#[test]
fn a_root_of_a_larger_unit_on_a_sealed_area_is_read_at_its_recorded_size_and_judged_by_its_whole_checksum()
 {
    let valid = |store: &Media| constructed(store, Slot::A, |_| {}, false);
    for unit in [8192u32, 12_288, 16_384] {
        let pieces = u64::from(unit / 4096);
        let peer = u64::from(unit);
        for other_version in [false, true] {
            let block = wide_root(unit, other_version, Slot::A);
            let case = format!("unit {unit}, another version {other_version}");
            let mut torn = block.clone();
            torn[5000] ^= 1;
            let slot_a: Vec<u64> = (0..pieces).map(|piece| piece * 4096).collect();
            {
                let _facts = OneBlock::hold(BlockWrite::Sealed);
                let (outcome, writes, reads) = cold_faulting(&planted(0, &block), None);
                let alone = refusals(other_version, Slot::A);
                assert_eq!((outcome, writes), (alone, 0), "{case}: whole in slot A");
                assert_eq!(reads, [&slot_a[..], &[peer]].concat(), "{case}");

                let store = planted(4096, &block);
                valid(&store);
                let (outcome, writes, reads) = cold_faulting(&store, None);
                assert_eq!(
                    (outcome, writes, reads),
                    (
                        MetadataOutcome::Open,
                        2,
                        read_twice(&[&[0, 4096][..], &CANDIDATES[..]].concat(), &[0])
                    ),
                    "{case}: slot B at byte 4096 is one sealed block on the bytes held"
                );

                let store = planted(4096, &torn);
                valid(&store);
                assert_eq!(
                    cold(&store),
                    (MetadataOutcome::Open, 2),
                    "{case}: torn beside a valid peer"
                );
                let (outcome, writes, reads) = cold_faulting(&planted(0, &torn), None);
                assert_eq!(
                    (outcome, writes),
                    (MetadataOutcome::Unformatted, 0),
                    "{case}: torn with no root in any peer"
                );
                assert_eq!(
                    reads,
                    read_twice(&[&slot_a[..], &[4096], &CANDIDATES[..]].concat(), &[]),
                    "{case}"
                );
                for fault in FAILS {
                    let (outcome, writes, _) = cold_faulting(&planted(0, &block), Some((1, fault)));
                    assert_eq!(
                        (outcome, writes),
                        (MetadataOutcome::SlotUnreadable { slot: Slot::A }, 0),
                        "{case}: {fault:?} on the wider read"
                    );
                }
            }
            let (outcome, writes, reads) = cold_faulting(&planted(0, &block), None);
            let atomic = match other_version {
                false => MetadataOutcome::FormatMismatch,
                true => MetadataOutcome::Unsupported {
                    slot: Slot::A,
                    version: 0x8003,
                },
            };
            assert_eq!(
                (outcome, writes, reads),
                (atomic, 0, vec![0, 4096]),
                "{case}: atomic area"
            );
        }
    }
}

#[test]
fn a_whole_slot_b_of_a_longer_layout_refuses_a_sealed_cold_attach_whatever_damaged_its_slot_a() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    type Damage = fn(&mut [u8]);
    let damages: [(&str, Damage); 3] = [
        ("a failed checksum", |root| root[5000] ^= 1),
        ("a lost magic", |root| root[..8].fill(0)),
        ("a damaged unit field", |root| {
            root[12..16].copy_from_slice(&0x1234u32.to_le_bytes())
        }),
    ];
    for unit in [8192u32, 12_288, 16_384] {
        let pieces = u64::from(unit / 4096);
        let peer = u64::from(unit);
        let wide_b: Vec<u64> = (0..pieces).map(|piece| peer + piece * 4096).collect();
        for other_version in [false, true] {
            for (name, damage) in damages {
                let case = format!("unit {unit}, another version {other_version}, {name}");
                let mut slot_a = wide_root(unit, other_version, Slot::A);
                damage(&mut slot_a);
                let store = planted(0, &slot_a);
                let whole_b = wide_root(unit, other_version, Slot::B);
                store.borrow_mut()[unit as usize..2 * unit as usize].copy_from_slice(&whole_b);
                let before = store.borrow().clone();
                let (outcome, writes, reads) = cold_faulting(&store, None);
                assert_eq!(
                    (outcome, writes),
                    (refusals(other_version, Slot::B), 0),
                    "{case}"
                );
                assert!(
                    reads.ends_with(&wide_b),
                    "{case}: the last reads take slot B of the longer layout: {reads:?}"
                );
                assert!(*store.borrow() == before, "{case}: the media is unchanged");
                let first = reads.len() - wide_b.len();
                for (nth, fault) in
                    (first..reads.len()).flat_map(|nth| FAILS.map(|fault| (nth, fault)))
                {
                    let (outcome, writes, faulted) = cold_faulting(&store, Some((nth, fault)));
                    assert_eq!(
                        (outcome, writes, &faulted[..]),
                        (
                            MetadataOutcome::SlotUnreadable { slot: Slot::B },
                            0,
                            &reads[..=nth]
                        ),
                        "{case}: {fault:?} at piece {} of slot B of the longer layout",
                        nth - first
                    );
                }
                store.borrow_mut()[unit as usize + 5000] ^= 1;
                assert_eq!(
                    cold(&store),
                    (MetadataOutcome::Unformatted, 0),
                    "{case}: slot B changed by one byte"
                );
            }
        }
    }
    let torn_at = |unit: u64| -> Vec<u64> {
        let slot_a = (0..unit / 4096).map(|piece| piece * 4096);
        slot_a
            .chain([4096])
            .chain(CANDIDATES)
            .chain([unit])
            .collect()
    };
    for recorded in [32_768u32, 20_480] {
        let mut past = wide_root(16_384, false, Slot::A);
        past[12..16].copy_from_slice(&recorded.to_le_bytes());
        let (outcome, writes, reads) = cold_faulting(&planted(0, &past), None);
        assert_eq!(
            (outcome, writes, reads),
            (
                MetadataOutcome::Unformatted,
                0,
                read_twice(&torn_at(u64::from(recorded)), &[])
            ),
            "a recorded unit of {recorded} bytes on a block that verifies at no length is read at that length, \
             reads torn and the cold decision goes on to slot B, the candidates and the block at byte {recorded}"
        );
    }
    let mut past = wide_root(16_384, false, Slot::A);
    past[12..16].copy_from_slice(&0xFFFF_F000u32.to_le_bytes());
    let (outcome, writes, reads) = cold_faulting(&planted(0, &past), None);
    assert_eq!(
        (outcome, writes, reads),
        (
            MetadataOutcome::Unformatted,
            0,
            read_twice(&[&[0, 4096][..], &CANDIDATES[..]].concat(), &[])
        ),
        "a recorded unit above the wider read's bound is judged on the bytes held"
    );
    let misplaced = planted(8192, &wide_root(16_384, false, Slot::B));
    let (outcome, writes, reads) = cold_faulting(&misplaced, None);
    assert_eq!(
        (outcome, writes, reads),
        (
            MetadataOutcome::Unformatted,
            0,
            read_twice(&[&[0, 4096][..], &CANDIDATES[..]].concat(), &[])
        ),
        "a root that records 16384 bytes at byte 8192 is no root of that offset"
    );
    let mut untiled = vec![0; 12_288];
    super::super::recovery::encode(
        Crc32c::detect(),
        Layout {
            unit: 12_288,
            metadata_units: 16,
        },
        FORMAT,
        &Root::reset(
            3,
            crate::storage::TEST_CLOCK.encode(),
            crate::storage::TEST_FEED.encode(),
        ),
        Slot::A,
        &mut untiled,
    );
    let (outcome, writes, reads) = cold_faulting(&planted(0, &untiled), None);
    assert_eq!(
        (outcome, writes, reads),
        (
            MetadataOutcome::FormatMismatch,
            0,
            vec![0, 4096, 8192, 12_288]
        ),
        "a whole longer root is read whole whatever prefix it records"
    );
    let mut role = wide_root(8192, true, Slot::A);
    role[10] = 2;
    super::super::recovery::sealed_tests::reseal(&mut role);
    let (outcome, writes, _) = cold_faulting(&planted(0, &role), None);
    assert_eq!(
        (outcome, writes),
        (
            MetadataOutcome::Unsupported {
                slot: Slot::A,
                version: 0x8003
            },
            0
        ),
        "a whole longer block of another role and version"
    );
    let (outcome, writes, reads) = cold_faulting(&media(MEDIA), None);
    assert_eq!((outcome, writes), (MetadataOutcome::Unformatted, 0));
    assert_eq!(
        reads,
        read_twice(&[&[0, 4096][..], &CANDIDATES[..]].concat(), &[]),
        "blank"
    );
    for (at, _) in CANDIDATES.iter().enumerate() {
        for fault in FAILS {
            let (outcome, writes, _) = cold_faulting(&media(MEDIA), Some((2 + at, fault)));
            assert_eq!(
                (outcome, writes),
                (MetadataOutcome::SlotUnreadable { slot: Slot::B }, 0),
                "{fault:?} at candidate {at} of a blank device"
            );
        }
    }
}

pub(super) fn torn_wide_beside_valid(unit: u32) -> Media {
    let store = media(MEDIA);
    let records = |block: &mut [u8]| block[12..16].copy_from_slice(&unit.to_le_bytes());
    constructed(&store, Slot::A, records, false);
    constructed(&store, Slot::B, |_| {}, false);
    store
}

pub(super) fn cold_then_format(
    store: &Media,
) -> (
    MetadataOutcome,
    Result<(), MetadataOutcome>,
    usize,
    Vec<u64>,
) {
    let (arena, storage) = (root_arena(), plain(2));
    let (disk, control) = over(store);
    let mut volume = attach(&storage, &arena, disk);
    for _ in 0..ROUNDS {
        if !matches!(volume.metadata_outcome(), MetadataOutcome::Bootstrapping) {
            break;
        }
        tick(&mut volume, &control);
    }
    let outcome = volume.metadata_outcome();
    refused_ending(&storage, &volume, outcome, &"cold_then_format");
    let reads = read_starts(&control);
    let requested = volume.format_from(fixture_format);
    for _ in 0..8 {
        tick(&mut volume, &control);
    }
    (
        outcome,
        requested,
        super::bootstrap_tests::writes(&control).len(),
        reads,
    )
}

#[test]
fn a_torn_sealed_slot_a_that_records_a_longer_unit_recovers_over_the_whole_sealed_slot_b_at_byte_4096()
 {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for unit in [8192u32, 12_288, 16_384] {
        let case = format!("unit {unit}");
        let slot_a: Vec<u64> = (0..u64::from(unit / 4096))
            .map(|piece| piece * 4096)
            .collect();
        let probes = read_twice(&[&slot_a[..], &[4096], &CANDIDATES[..]].concat(), &[4096]);
        let store = torn_wide_beside_valid(unit);
        let (outcome, requested, writes, reads) = cold_then_format(&store);
        assert_eq!(
            (outcome, requested, writes),
            (MetadataOutcome::Open, Err(MetadataOutcome::Open), 2),
            "{case}: the attach opens over slot B and refuses the format request"
        );
        assert_eq!(
            reads, probes,
            "{case}: slot A's pieces, slot B at its own block, each candidate, then a second read of slot A's first block and of each candidate"
        );
        assert_eq!(
            decoded_roots(&store, LAYOUT).map(|root| root.map(|(format, _)| format)),
            [Some(FORMAT), Some(FORMAT)],
            "{case}: the RESET keeps the device's format"
        );
        let (disk, control) = over(&torn_wide_beside_valid(unit));
        let (arena, storage) = (root_arena(), plain(2));
        let mut volume = attach(&storage, &arena, disk);
        assert_eq!(run(&mut volume, &control), MetadataOutcome::Open, "{case}");
        assert_eq!(
            super::bootstrap_tests::writes(&control),
            [0, 4096],
            "{case}: the RESET writes the torn slot A first"
        );
        let store = torn_wide_beside_valid(unit);
        let above = super::super::volume_fixture::SESSION << 8;
        place(
            &store,
            LAYOUT,
            FORMAT,
            &Root::reset(
                above,
                crate::storage::TEST_CLOCK.encode(),
                crate::storage::TEST_FEED.encode(),
            ),
            Slot::B,
        );
        let (outcome, requested, writes, reads) = cold_then_format(&store);
        assert_eq!(
            (outcome, requested, writes),
            (
                MetadataOutcome::StaleSession,
                Err(MetadataOutcome::StaleSession),
                0
            ),
            "{case}: a slot B root above the attaching session refuses"
        );
        assert_eq!(
            reads,
            [&slot_a[..], &[4096]].concat(),
            "{case}: a refusal that writes nothing reads no candidate"
        );
    }
}

#[test]
fn a_whole_root_at_the_longer_unit_of_a_torn_slot_a_refuses_beside_a_whole_sealed_slot_b() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for unit in [8192u32, 12_288, 16_384] {
        let pieces = u64::from(unit / 4096);
        let peer = u64::from(unit);
        let wide_b: Vec<u64> = (0..pieces).map(|piece| peer + piece * 4096).collect();
        for other_version in [false, true] {
            let case = format!("unit {unit}, another version {other_version}");
            let store = torn_wide_beside_valid(unit);
            let whole_b = wide_root(unit, other_version, Slot::B);
            store.borrow_mut()[unit as usize..2 * unit as usize].copy_from_slice(&whole_b);
            let before = store.borrow().clone();
            let (outcome, writes, reads) = cold_faulting(&store, None);
            assert_eq!(
                (outcome, writes),
                (beside_valid(other_version), 0),
                "{case}"
            );
            let probes = [
                &(0..pieces).map(|piece| piece * 4096).collect::<Vec<_>>()[..],
                &[4096],
                &CANDIDATES
                    .into_iter()
                    .filter(|&at| at < peer)
                    .collect::<Vec<_>>()[..],
            ]
            .concat();
            assert_eq!(reads, [&probes[..], &wide_b[..]].concat(), "{case}");
            assert!(*store.borrow() == before, "{case}: the media is unchanged");
            let (outcome, requested, writes, _) = cold_then_format(&store);
            assert_eq!(
                (outcome, requested, writes),
                (
                    beside_valid(other_version),
                    Err(beside_valid(other_version)),
                    0
                ),
                "{case}: behind a format request"
            );
            for nth in probes.len()..reads.len() {
                for fault in FAILS {
                    let (outcome, writes, faulted) = cold_faulting(&store, Some((nth, fault)));
                    assert_eq!(
                        (outcome, writes, &faulted[..]),
                        (
                            MetadataOutcome::SlotUnreadable { slot: Slot::B },
                            0,
                            &reads[..=nth]
                        ),
                        "{case}: {fault:?} at piece {} of the root at byte {unit}",
                        nth - probes.len()
                    );
                }
            }
            store.borrow_mut()[unit as usize + 5000] ^= 1;
            assert_eq!(
                cold(&store),
                (MetadataOutcome::Open, 2),
                "{case}: the root at byte {unit} changed by one byte is torn"
            );
        }
        let clean = cold_faulting(&torn_wide_beside_valid(unit), None).2;
        for nth in 0..clean.len() {
            for fault in FAILS {
                let slot = if nth < pieces as usize || clean[nth] == 0 {
                    Slot::A
                } else {
                    Slot::B
                };
                let store = torn_wide_beside_valid(unit);
                let (outcome, writes, faulted) = cold_faulting(&store, Some((nth, fault)));
                assert_eq!(
                    (outcome, writes, &faulted[..]),
                    (MetadataOutcome::SlotUnreadable { slot }, 0, &clean[..=nth]),
                    "unit {unit}: {fault:?} at read {nth} beside a whole slot B"
                );
            }
        }
    }
}

#[test]
fn a_torn_sealed_slot_b_that_records_a_longer_unit_begins_no_fold_at_byte_4096() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let profile = PersistenceProfile::derive(&facts(BUFFER)).expect("the facts derive");
    let area = Area::new(profile, LAYOUT.metadata_units, BlockWrite::Sealed).expect("sealed");
    for unit in [8192u32, 12_288, 16_384] {
        let pair = || {
            let store = media(MEDIA);
            constructed(&store, Slot::A, |_| {}, false);
            let records = |block: &mut [u8]| block[12..16].copy_from_slice(&unit.to_le_bytes());
            constructed(&store, Slot::B, records, false);
            store
        };
        let slot_b = block_at(&pair(), 4096);
        assert!(
            matches!(
                probe(Crc32c::detect(), &area, &slot_b, Slot::B, true),
                Probe::Decoded(Err(Undecodable::Invalid))
            ),
            "unit {unit}: slot B is one sealed block on the bytes held"
        );
        let (outcome, writes, reads) = cold_faulting(&pair(), None);
        assert_eq!(
            (outcome, writes, reads),
            (
                MetadataOutcome::Open,
                2,
                read_twice(&[&[0, 4096][..], &CANDIDATES[..]].concat(), &[0])
            ),
            "unit {unit}: slot B's read ends at byte 8192, and slot B's block and each candidate are read twice"
        );
    }
}

#[derive(Debug, Clone, Copy)]
enum Sealed {
    Valid,
    Torn,
    NoMagic,
}

fn sealed(store: &Media, slot: Slot, state: Sealed) {
    match state {
        Sealed::Valid => constructed(store, slot, |_| {}, false),
        Sealed::Torn => constructed(store, slot, |block| block[3000] ^= 1, false),
        Sealed::NoMagic => constructed(store, slot, |block| block[..8].fill(0), false),
    }
}

fn beside_wide(a: Sealed, b: Sealed, at: Option<(u64, bool)>) -> Media {
    let store = media(MEDIA);
    sealed(&store, Slot::A, a);
    sealed(&store, Slot::B, b);
    if let Some((at, other_version)) = at {
        let unit = u32::try_from(at).unwrap();
        let whole = wide_root(unit, other_version, Slot::B);
        store.borrow_mut()[at as usize..2 * at as usize].copy_from_slice(&whole);
    }
    store
}

pub(super) fn beside_valid(other_version: bool) -> MetadataOutcome {
    match other_version {
        false => MetadataOutcome::FormatMismatch,
        true => MetadataOutcome::Unsupported {
            slot: Slot::B,
            version: 0x8003,
        },
    }
}

const RESETS: [(Sealed, Sealed); 4] = [
    (Sealed::NoMagic, Sealed::Valid),
    (Sealed::Torn, Sealed::Valid),
    (Sealed::Valid, Sealed::Torn),
    (Sealed::Valid, Sealed::Valid),
];

#[test]
fn a_whole_root_at_a_longer_layouts_slot_b_refuses_a_sealed_cold_reset_with_no_write() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for (a, b) in RESETS {
        let (outcome, writes, reads) = cold_faulting(&beside_wide(a, b, None), None);
        assert_eq!(
            (outcome, writes),
            (MetadataOutcome::Open, 2),
            "{a:?} {b:?}: no root at a longer offset"
        );
        let rooted: Vec<u64> = [(a, 0), (b, 4096)]
            .into_iter()
            .filter(|(state, _)| matches!(state, Sealed::Valid))
            .map(|(_, at)| at)
            .collect();
        assert_eq!(
            reads,
            read_twice(&[&[0, 4096][..], &CANDIDATES[..]].concat(), &rooted),
            "{a:?} {b:?}: five reads, then a second read of each block that holds no valid root, ahead of the first write"
        );
        for at in CANDIDATES {
            for other_version in [false, true] {
                let case = format!(
                    "{a:?} {b:?}, a whole root at byte {at}, another version {other_version}"
                );
                let store = beside_wide(a, b, Some((at, other_version)));
                let before = store.borrow().clone();
                let (outcome, requested, writes, _) = cold_then_format(&store);
                let refused = beside_valid(other_version);
                assert_eq!(
                    (outcome, requested, writes),
                    (refused, Err(refused), 0),
                    "{case}"
                );
                assert!(*store.borrow() == before, "{case}: the media is unchanged");
                let (_, _, reads) = cold_faulting(&store, None);
                let first = 2 + CANDIDATES.iter().position(|&c| c == at).unwrap();
                for nth in first..reads.len() {
                    for fault in FAILS {
                        let (outcome, writes, faulted) = cold_faulting(
                            &beside_wide(a, b, Some((at, other_version))),
                            Some((nth, fault)),
                        );
                        assert_eq!(
                            (outcome, writes, &faulted[..]),
                            (
                                MetadataOutcome::SlotUnreadable { slot: Slot::B },
                                0,
                                &reads[..=nth]
                            ),
                            "{case}: {fault:?} at read {nth}"
                        );
                    }
                }
                let store = beside_wide(a, b, Some((at, other_version)));
                store.borrow_mut()[at as usize + 5000] ^= 1;
                assert_eq!(
                    cold(&store),
                    (MetadataOutcome::Open, 2),
                    "{case}: changed by one byte"
                );
            }
        }
        for nth in 2..2 + CANDIDATES.len() {
            for fault in FAILS {
                let (outcome, writes, _) =
                    cold_faulting(&beside_wide(a, b, None), Some((nth, fault)));
                assert_eq!(
                    (outcome, writes),
                    (MetadataOutcome::SlotUnreadable { slot: Slot::B }, 0),
                    "{a:?} {b:?}: {fault:?} at candidate read {nth}"
                );
            }
        }
    }
}

/// `planted` arms its plant for its body and puts back the plant the thread held before, when the body returns and
/// when it unwinds. The reissue probe arms its own plant the same way, so an outer plant stands again behind it.
#[test]
fn a_plant_scope_puts_back_the_thread_s_prior_plant_on_return_and_on_unwind() {
    use super::super::volume_fixture::{BootstrapPlant, attach_probing, planted};
    use super::PLANT;
    let (outer, inner) = (
        BootstrapPlant::InvalidAsUnread,
        BootstrapPlant::InvalidAsOtherLayout,
    );
    assert_eq!(PLANT.get(), None);
    planted(outer, || {
        assert_eq!(PLANT.get(), Some(outer));
        planted(inner, || assert_eq!(PLANT.get(), Some(inner)));
        assert_eq!(PLANT.get(), Some(outer), "behind an inner scope");
        let (storage, arena) = (plain(2), root_arena());
        let probe = attach_probing(&storage, &arena, &media(MEDIA), session_at(1, 1), true);
        assert!(probe.is_ok(), "the reissue probe attaches");
        assert_eq!(PLANT.get(), Some(outer), "behind the reissue probe");
    });
    assert_eq!(PLANT.get(), None, "behind the outer scope");
    let unwound = std::panic::catch_unwind(|| planted(outer, || panic!("the scope unwinds")));
    assert!(unwound.is_err());
    assert_eq!(PLANT.get(), None, "behind an unwound scope");
}

const ARBITRARY: u64 = 0x0725_B1A4_C0DE_5EED;

#[test]
fn a_never_formatted_sealed_device_reads_the_same_blocks_and_formats_on_request_whatever_bytes_it_holds()
 {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let zeroed = media(MEDIA);
    let arbitrary = media(MEDIA);
    let mut words = crate::storage::seeded::SplitMix64::new(ARBITRARY);
    for word in arbitrary.borrow_mut()[..2 * 32_768].as_chunks_mut::<8>().0 {
        *word = words.next_u64().to_le_bytes();
    }
    for at in [0, 4096, 8192, 12_288, 16_384] {
        assert!(
            arbitrary.borrow()[at..at + 4096]
                .iter()
                .any(|&byte| byte != 0),
            "seed {ARBITRARY:#x}: the block at byte {at} holds nonzero bytes"
        );
    }
    let blank = read_twice(&[&[0, 4096][..], &CANDIDATES[..]].concat(), &[]);
    for (name, store) in [("zeroed", zeroed), ("arbitrary", arbitrary)] {
        let before = store.borrow().clone();
        let (outcome, writes, reads) = cold_faulting(&store, None);
        assert_eq!(
            (outcome, writes, &reads),
            (MetadataOutcome::Unformatted, 0, &blank),
            "{name}, seed {ARBITRARY:#x}"
        );
        assert!(*store.borrow() == before, "{name}: the media is unchanged");
        let (outcome, requested, writes, reads) = cold_then_format(&store);
        assert_eq!(
            (outcome, requested, writes, &reads),
            (MetadataOutcome::Unformatted, Ok(()), 2, &blank),
            "{name}, seed {ARBITRARY:#x}: the format request writes both roots"
        );
        let roots = decoded_roots(&store, LAYOUT);
        assert!(
            roots.iter().all(Option::is_some),
            "{name}: both roots decode after the format"
        );
    }
}

#[test]
fn the_block_write_verdict_is_stored_by_the_attach_that_wins_and_by_no_query_or_refused_attach() {
    use super::super::portable::scripted::ScriptedClock;
    use super::super::volume_fixture::{DEPTH, TICK};
    let (arena, storage) = (root_arena(), plain(2));
    let store = media(MEDIA);
    assert_eq!(storage.block_write(), None);
    {
        let _facts = OneBlock::hold(BlockWrite::Sealed);
        let (disk, _control) = over(&store);
        super::Volume::attach_charge(
            &storage,
            &arena,
            &disk,
            &*ScriptedClock::trusted(),
            &ServingAuthority::fixture(),
            DEPTH,
            TICK,
        )
        .expect("the sealed facts pass the attach's checks");
        assert_eq!(storage.block_write(), None, "a query stores no verdict");
    }
    let (disk, _control) = over(&store);
    let _volume = attach(&storage, &arena, disk);
    assert_eq!(storage.block_write(), Some(BlockWrite::Atomic));
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (disk, _control) = over(&store);
    super::Volume::attach_charge(
        &storage,
        &arena,
        &disk,
        &*ScriptedClock::trusted(),
        &ServingAuthority::fixture(),
        DEPTH,
        TICK,
    )
    .expect("the sealed facts pass the attach's checks");
    let refused = attach_under(&storage, &arena, &store, ServingAuthority::fixture());
    assert!(matches!(refused, Err(AttachError::AlreadyAttached)));
    assert_eq!(
        storage.block_write(),
        Some(BlockWrite::Atomic),
        "a query and a refused attach of the other verdict leave the word"
    );
    let (arena, storage) = (root_arena(), plain(2));
    let (disk, _control) = over(&media(MEDIA));
    let _volume = attach(&storage, &arena, disk);
    assert_eq!(storage.block_write(), Some(BlockWrite::Sealed));
}

#[test]
fn a_refused_second_attach_leaves_the_first_attachs_pair() {
    use super::super::portable::scripted::ScriptedClock;
    use super::super::volume_fixture::{DEPTH, TICK};
    let other = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    for area in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let (arena, storage, store) = (root_arena(), plain(1), media(MEDIA));
        let (winner, loser) = (session_at(3, 1), crate::storage::session_on(other, 4, 5));
        let pair = Some((winner.shard(), winner.get()));
        assert!(loser.shard() != winner.shard() && loser.get() != winner.get());
        let authority = ServingAuthority::fixture_under(winner);
        let won = attach_under(&storage, &arena, &store, authority).expect("the first attach wins");
        assert_eq!(storage.attached_pair(), pair, "{area:?}");
        let authority = ServingAuthority::fixture_under(loser);
        let (disk, _control) = over(&store);
        super::Volume::attach_charge(
            &storage,
            &arena,
            &disk,
            &*ScriptedClock::trusted(),
            &authority,
            DEPTH,
            TICK,
        )
        .expect("the query passes the attach's checks");
        assert_eq!(
            storage.attached_pair(),
            pair,
            "{area:?}: a query leaves the pair"
        );
        let refused = attach_under(&storage, &arena, &store, authority);
        assert!(matches!(refused, Err(AttachError::AlreadyAttached)));
        assert_eq!(
            storage.attached_pair(),
            pair,
            "{area:?}: the winner's pair stays"
        );
        assert_eq!(storage.block_write(), Some(area), "{area:?}");
        drop(won);
    }
}

#[test]
fn a_stage_encoded_under_the_other_verdict_is_refused_before_any_unit_write() {
    use super::super::ledger::EngineBudget;
    use super::super::recovery::checkpoint_tests::{checkpoint as named, entries};
    for area in [BlockWrite::Sealed, BlockWrite::Atomic] {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let other = match area {
            BlockWrite::Sealed => BlockWrite::Atomic,
            BlockWrite::Atomic => BlockWrite::Sealed,
        };
        let store = media(MEDIA);
        let tenure = session_at(3, 1);
        let held = tenure.get();
        let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
        let buffers = arena(16);
        let authority = ServingAuthority::fixture_under(tenure).laid_out(SLOTS);
        let (mut volume, control) =
            attach_under(&storage, &buffers, &store, authority).expect("the attach admits");
        bootstrap(&mut volume, &control);
        let checkpoint = named(6);
        assert_eq!(checkpoint.session, held);
        let staged = |write: BlockWrite| {
            let mut possible = PossiblyNamed::new((checkpoint.shard, held), SLOTS, None);
            let crc = (Crc32c::detect(), write);
            let budget = EngineBudget::unlimited();
            let stage =
                StagedCheckpoint::new(crc, &mut possible, (checkpoint, &entries(13)), &budget);
            (possible, stage.expect("the entries stage"))
        };
        let before = submitted(&control, Operation::Write).len();
        let (possible, mut stage) = staged(other);
        assert_eq!(
            volume.stage_unit_write(&possible, &mut stage, 0),
            Err(super::checkpoint::UnitRefused::Encoding),
            "{area:?}"
        );
        for _ in 0..8 {
            tick(&mut volume, &control);
        }
        assert_eq!(
            submitted(&control, Operation::Write).len(),
            before,
            "{area:?}"
        );
        let (possible, mut stage) = staged(area);
        assert_eq!(volume.stage_unit_write(&possible, &mut stage, 0), Ok(()));
        for _ in 0..8 {
            tick(&mut volume, &control);
        }
        assert_eq!(
            submitted(&control, Operation::Write).len(),
            before + 1,
            "{area:?}: the matching stage writes its unit"
        );
    }
}

#[test]
fn a_suffix_log_opened_before_a_sealed_attach_fails_the_metadata_and_writes_no_block() {
    use super::super::volume_fixture::Device;
    use super::warm::sim_tests::{SUFFIX_LIMITS, layout};
    use crate::failover::records::Suffix;
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let storage = suffix_storage(1);
    let buffers = arena_with(4, 9);
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end: 16,
    };
    let opened = storage.with_suffix(|log| {
        log.open(
            (Crc32c::detect(), shard()),
            (SUFFIX_LIMITS, &layout()),
            own,
            0,
        )
    });
    assert_eq!(opened, Ok(true), "the log opens with no verdict stored");
    let store = media(MEDIA);
    let authority = ServingAuthority::fixture_under(predecessor_session()).laid_out(layout());
    let (mut volume, control) =
        attach_under(&storage, &buffers, &store, authority).expect("the sealed attach admits");
    bootstrap(&mut volume, &control);
    assert_eq!(storage.block_write(), Some(BlockWrite::Sealed));
    let mut dev = Device { volume, control };
    let unspent = dev.volume.recovery_io_peak();
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).expect("the fill publishes"));
    assert_eq!(
        dev.volume.metadata_outcome(),
        MetadataOutcome::Open,
        "premise: the metadata is open before the block seals"
    );
    for _ in 0..16 {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        dev.volume.metadata_outcome(),
        MetadataOutcome::MetadataFailed
    );
    assert!(
        delta_writes(&dev.control).is_empty(),
        "no block of the atomic encoding reaches the sealed area"
    );
    assert_eq!(dev.volume.recovery_io_peak(), unspent, "no block is taken");
    assert_eq!(
        storage.with_suffix(|log| log.pending()),
        Ok(true),
        "the block stays pending"
    );
    assert!(storage.is_closed(), "admission closes");
}

#[test]
fn a_stage_of_another_session_or_shard_is_refused_before_any_unit_write() {
    use super::super::ledger::EngineBudget;
    use super::super::recovery::checkpoint::Checkpoint;
    use super::super::recovery::checkpoint_tests::entries;
    use super::checkpoint::UnitRefused;
    let other = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    for area in [BlockWrite::Sealed, BlockWrite::Atomic] {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let store = media(MEDIA);
        let held = session_at(3, 1).get();
        let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
        let buffers = arena(16);
        let authority = ServingAuthority::fixture_under(session_at(3, 1)).laid_out(SLOTS);
        let (mut volume, control) =
            attach_under(&storage, &buffers, &store, authority).expect("the attach admits");
        bootstrap(&mut volume, &control);
        let staged = |(shard, session), write| {
            let mut possible = PossiblyNamed::new((shard, session), SLOTS, None);
            let crc = (Crc32c::detect(), write);
            let checkpoint = Checkpoint {
                shard,
                session,
                capture: 6,
            };
            let budget = EngineBudget::unlimited();
            let stage =
                StagedCheckpoint::new(crc, &mut possible, (checkpoint, &entries(13)), &budget);
            (possible, stage.expect("the entries stage"))
        };
        let before = submitted(&control, Operation::Write).len();
        let generation = (shard(), session_at(2, 1).get());
        for pair in [(shard(), session_at(3, 2).get()), (other, held), generation] {
            let (mut possible, mut stage) = staged(pair, area);
            assert_eq!(
                volume.stage_unit_write(&possible, &mut stage, 0),
                Err(UnitRefused::Tenure),
                "{area:?} {pair:?}"
            );
            for unit in 1..=stage.units().len() as u32 {
                assert_eq!(
                    volume.stage_unit_write(&possible, &mut stage, unit),
                    Err(UnitRefused::Tenure),
                    "{area:?} {pair:?}: unit {unit}"
                );
            }
            for _ in 0..8 {
                tick(&mut volume, &control);
            }
            let writes = submitted(&control, Operation::Write).len();
            assert_eq!(writes, before, "{area:?} {pair:?}: no write is submitted");
            stage.abandon(&mut possible);
            let quarantined = possible.quarantined();
            assert!(
                quarantined.is_empty(),
                "{area:?} {pair:?}: the stage is unmarked"
            );
        }
        let flipped = match area {
            BlockWrite::Sealed => BlockWrite::Atomic,
            BlockWrite::Atomic => BlockWrite::Sealed,
        };
        let foreign = (shard(), session_at(3, 2).get());
        let (mut possible, mut stage) = staged(foreign, flipped);
        assert_eq!(
            volume.stage_unit_write(&possible, &mut stage, 0),
            Err(UnitRefused::Tenure),
            "{area:?}: the tenure test precedes the encoding test"
        );
        let unreserved = PossiblyNamed::new(foreign, SLOTS, None);
        assert_eq!(
            volume.stage_unit_write(&unreserved, &mut stage, 0),
            Err(UnitRefused::Unreserved),
            "{area:?}: the reservation test precedes the tenure test"
        );
        stage.abandon(&mut possible);
        let (mut possible, mut stage) = staged((shard(), held), area);
        let slot = stage.slot();
        assert_eq!(volume.stage_unit_write(&possible, &mut stage, 0), Ok(()));
        for _ in 0..8 {
            tick(&mut volume, &control);
        }
        let writes = submitted(&control, Operation::Write).len();
        assert_eq!(writes, before + 1, "{area:?}: the control writes its unit");
        stage.abandon(&mut possible);
        assert_eq!(
            possible.quarantined(),
            [slot],
            "{area:?}: the control is marked"
        );
    }
}

#[test]
fn a_pending_log_of_another_session_or_shard_fails_the_metadata_and_writes_no_block() {
    use super::super::budget::WorkBudget;
    use super::super::volume_fixture::Device;
    use super::warm::sim_tests::{SUFFIX_LIMITS, layout};
    use crate::failover::records::Suffix;
    let other = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    let own = (shard(), predecessor_session().get());
    let later = (shard(), session_at(3, 4).get());
    let generation = (shard(), session_at(2, 3).get());
    assert_eq!(
        generation.1 as u32, own.1 as u32,
        "premise: the epochs agree"
    );
    for area in [BlockWrite::Sealed, BlockWrite::Atomic] {
        let arms = [later, (other, own.1), generation, own];
        for ((log_shard, log_session), sealed) in arms
            .into_iter()
            .flat_map(|pair| [(pair, false), (pair, true)])
        {
            let pair = (log_shard, log_session);
            let arm = format!("{area:?}: the log of {pair:?}, presealed {sealed}");
            let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
            let storage = suffix_storage(1);
            let buffers = arena_with(4, 9);
            let store = media(MEDIA);
            let authority =
                ServingAuthority::fixture_under(predecessor_session()).laid_out(layout());
            let (mut volume, control) =
                attach_under(&storage, &buffers, &store, authority).expect("the attach admits");
            bootstrap(&mut volume, &control);
            let suffix = Suffix {
                session: log_session,
                start: 0,
                certified: 0,
                end: 16,
            };
            let identity = (Crc32c::detect(), log_shard);
            let opened = storage
                .with_suffix(|log| log.open(identity, (SUFFIX_LIMITS, &layout()), suffix, 0));
            assert_eq!(opened, Ok(true), "{arm}: premise: the log opens");
            let mut dev = Device { volume, control };
            let unspent = dev.volume.recovery_io_peak();
            drop(publish(&storage, &mut dev, &key(1), &[1; 40]).expect("the fill publishes"));
            assert_eq!(
                dev.volume.metadata_outcome(),
                MetadataOutcome::Open,
                "{arm}: premise: the metadata is open before the seal"
            );
            if sealed {
                storage.with_suffix(|log| log.seal_cut()).unwrap();
                assert_eq!(
                    storage.with_suffix(|log| log.pending()),
                    Ok(true),
                    "{arm}: premise: a block is pending before the first drain"
                );
                let mut budget = WorkBudget::new(1 << 20);
                let removed = storage.invalidate(&key(1), 4, &mut budget);
                assert!(
                    removed.is_ok_and(|invalidated| invalidated.removed.is_some()),
                    "{arm}: premise: the removal's record enters the open block behind the sealed one"
                );
            }
            let before = storage.with_suffix(|log| (log.pending(), log.queued(), log.head()));
            for _ in 0..16 {
                tick(&mut dev.volume, &dev.control);
            }
            let peak = dev.volume.recovery_io_peak();
            if pair == own {
                assert!(peak.0 > unspent.0, "{arm}: the control takes its block");
            } else {
                assert_eq!(peak, unspent, "{arm}: no block is taken");
            }
            let (outcome, blocks) = (dev.volume.metadata_outcome(), delta_writes(&dev.control));
            if pair == own {
                assert_ne!(
                    outcome,
                    MetadataOutcome::MetadataFailed,
                    "{arm}: the control keeps the metadata"
                );
                assert!(!blocks.is_empty(), "{arm}: the control writes its block");
            } else {
                assert_eq!(
                    outcome,
                    MetadataOutcome::MetadataFailed,
                    "{arm}: the metadata fails"
                );
                assert!(blocks.is_empty(), "{arm}: no block is written");
                let kept =
                    storage.with_suffix(|log| (log.pending(), log.queued().0, log.queued().1 > 0));
                if sealed {
                    assert!(
                        before
                            .as_ref()
                            .is_ok_and(|&(_, (blocks, open), _)| blocks == 2 && open > 0),
                        "{arm}: premise: a sealed block and an open block with bytes, {before:?}"
                    );
                    assert_eq!(
                        storage.with_suffix(|log| (log.pending(), log.queued(), log.head())),
                        before,
                        "{arm}: the sealed block stays pending and the open block stays unsealed"
                    );
                } else {
                    assert_eq!(
                        kept,
                        Ok((false, 1, true)),
                        "{arm}: the record stays in the log's open block, unsealed"
                    );
                }
                assert!(storage.is_closed(), "{arm}: admission closes");
            }
        }
    }
}

/// A whole root of this version at a longer layout's slot B refuses `FormatMismatch` behind a slot A that lost its
/// magic. Zeroing the sealed blocks at byte offsets 0 and 4096 leaves the longer layout's slot B intact, so cold
/// attach still returns `FormatMismatch`.
/// After the first `ROOT_UNITS` units are zeroed, the next cold attach returns `Unformatted`.
#[test]
fn zeroing_the_root_area_clears_a_longer_layouts_slot_b_and_the_next_cold_attach_formats() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let root_area = ROOT_UNITS as usize * IO_UNIT;
    for unit in [8192u32, 12_288, 16_384] {
        let mut slot_a = wide_root(unit, false, Slot::A);
        slot_a[..8].fill(0);
        let store = planted(0, &slot_a);
        let whole_b = wide_root(unit, false, Slot::B);
        store.borrow_mut()[unit as usize..2 * unit as usize].copy_from_slice(&whole_b);
        assert_eq!(
            cold(&store),
            (MetadataOutcome::FormatMismatch, 0),
            "unit {unit}"
        );
        store.borrow_mut()[..2 * IO_UNIT].fill(0);
        assert_eq!(
            cold(&store),
            (MetadataOutcome::FormatMismatch, 0),
            "unit {unit}: two zeroed sealed blocks leave slot B of the longer layout"
        );
        store.borrow_mut()[..root_area].fill(0);
        let (outcome, requested, writes, _) = cold_then_format(&store);
        assert_eq!(
            (outcome, requested, writes),
            (MetadataOutcome::Unformatted, Ok(()), 2),
            "unit {unit}: the zeroed root area"
        );
        let roots = decoded_roots(&store, LAYOUT);
        assert!(
            roots.iter().all(Option::is_some),
            "unit {unit}: both roots decode after the format"
        );
    }
}

#[test]
fn the_scan_advances_for_an_invalid_candidate_alone_and_every_other_result_ends_the_bootstrap() {
    let foreign_at_b = MetadataOutcome::ForeignFormat {
        slot: Slot::B,
        version: 0x8003,
    };
    let unsupported_at_b = MetadataOutcome::Unsupported {
        slot: Slot::B,
        version: 0x8003,
    };
    let older = Undecodable::Foreign { version: 0x8003 };
    let other_role = Undecodable::Unsupported { version: 0x8003 };
    let probe = |valid: bool| {
        Some(if valid {
            valid_probe()
        } else {
            invalid_probe()
        })
    };
    for (name, a, b) in [
        ("two valid roots", true, true),
        ("a torn slot A", false, true),
        ("two invalid slots", false, false),
    ] {
        let own = a || b;
        let step = |candidate| scan_step(&(probe(a), probe(b)), candidate);
        assert_eq!(step(invalid_probe()), None, "{name}: an invalid candidate");
        assert_eq!(
            step(valid_probe()),
            Some(MetadataOutcome::FormatMismatch),
            "{name}: a root that decodes at a candidate"
        );
        assert_eq!(
            step(Err(Undecodable::ForeignLayout)),
            Some(MetadataOutcome::FormatMismatch),
            "{name}: a whole root of this version"
        );
        assert_eq!(
            step(Err(older)),
            Some(if own { unsupported_at_b } else { foreign_at_b }),
            "{name}: a whole root of another version"
        );
        assert_eq!(
            step(Err(other_role)),
            Some(unsupported_at_b),
            "{name}: a whole block of another version and another role"
        );
    }
}

#[test]
fn a_scan_whose_candidates_ran_out_ends_by_its_pair_its_label_and_its_bootstrap() {
    use super::super::recovery::Labeled;
    use super::metadata::{ScanEnd, scan_end};
    let zeroed = || Some(Err(Undecodable::Blank));
    let blank = (zeroed(), zeroed());
    let damaged = (Some(invalid_probe()), Some(invalid_probe()));
    let own = (Some(valid_probe()), Some(valid_probe()));
    let refused = |outcome| ScanEnd::Refused(outcome);
    let rows = [
        (
            "a blank pair under a committed label",
            &blank,
            Labeled::Committed(FORMAT),
            refused(MetadataOutcome::BlankDevice),
        ),
        (
            "a damaged pair under a committed label",
            &damaged,
            Labeled::Committed(FORMAT),
            refused(MetadataOutcome::SlotUnreadable { slot: Slot::A }),
        ),
        (
            "a blank pair under a pending label",
            &blank,
            Labeled::Pending(FORMAT),
            refused(MetadataOutcome::OtherDevice),
        ),
        (
            "a blank pair under no label",
            &blank,
            Labeled::Unlabeled,
            refused(MetadataOutcome::OtherDevice),
        ),
        (
            "the label's own pair",
            &own,
            Labeled::Committed(FORMAT),
            ScanEnd::Rooted,
        ),
        (
            "a blank pair under the shared label",
            &blank,
            Labeled::Shared,
            ScanEnd::Rooted,
        ),
    ];
    for (case, pair, label, warm) in rows {
        assert_eq!(
            scan_end(pair, label, false, true),
            warm,
            "{case}: a warm bootstrap ends by its gate"
        );
        assert_eq!(
            scan_end(pair, label, false, false),
            ScanEnd::Decide,
            "{case}: a cold bootstrap decides the pair, which is no warm pass"
        );
        for kind in [false, true] {
            assert_eq!(
                scan_end(pair, label, true, kind),
                ScanEnd::Confirm,
                "{case}: the cold-root reads confirm, warm {kind}"
            );
        }
    }
}

fn valid_probe() -> Result<(FormatId, Root), Undecodable> {
    Ok((
        FORMAT,
        Root::reset(
            3,
            crate::storage::TEST_CLOCK.encode(),
            crate::storage::TEST_FEED.encode(),
        ),
    ))
}

fn invalid_probe() -> Result<(FormatId, Root), Undecodable> {
    Err(Undecodable::Invalid)
}

#[test]
fn a_whole_older_root_at_byte_12288_between_two_blank_sealed_slots_ends_the_scan_foreign_at_slot_b()
{
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let store = planted(12_288, &wide_root(12_288, true, Slot::B));
    let before = store.borrow().clone();
    let (outcome, requested, writes, reads) = cold_then_format(&store);
    let foreign = MetadataOutcome::ForeignFormat {
        slot: Slot::B,
        version: 0x8003,
    };
    assert_eq!(
        (outcome, requested, writes),
        (foreign, Err(foreign), 0),
        "the attach and a format request refuse with no write"
    );
    assert_eq!(
        reads,
        [0, 4096, 8192, 12_288, 16_384, 20_480],
        "the two slots, the candidate at byte 8192, then the three pieces of the root at byte 12,288"
    );
    assert!(*store.borrow() == before, "the media is unchanged");
}

#[test]
fn a_format_request_during_the_slot_b_scan_is_refused_and_changes_nothing() {
    let blank = read_twice(&[&[0, 4096][..], &CANDIDATES[..]].concat(), &[]);
    for held in 0..blank.len() {
        format_refused_while_held(media(MEDIA), &blank, held);
    }
    let mut longer = wide_root(16_384, false, Slot::A);
    longer[12..16].copy_from_slice(&20_480u32.to_le_bytes());
    let slot_a: Vec<u64> = (0..5).map(|piece| piece * 4096).collect();
    let torn = read_twice(
        &[&slot_a[..], &[4096], &CANDIDATES[..], &[20_480]].concat(),
        &[],
    );
    for held in 0..torn.len() {
        format_refused_while_held(planted(0, &longer), &torn, held);
    }
}

/// `held` indexes the read the device holds. `reads` lists the read starts of a sealed cold attach over `store` that
/// ends `Unformatted`.
fn format_refused_while_held(store: Media, reads: &[u64], held: usize) {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let before = store.borrow().clone();
    let (arena, storage) = (root_arena(), plain(2));
    let (disk, control) = over(&store);
    let mut volume = attach(&storage, &arena, disk);
    let mut outstanding = None;
    for _ in 0..ROUNDS {
        tick(&mut volume, &control);
        if let Some(&read) = submitted(&control, Operation::Read).get(held) {
            outstanding = Some(read);
            break;
        }
    }
    let (token, start) = outstanding.expect("the bootstrap submits the held read");
    assert_eq!(start, reads[held], "the held read {held}");
    let start = format!("{start} (read {held})");
    control.hold(token);
    assert_eq!(
        volume.format_from(|_| panic!(
            "the read at byte {start} held: a refused format request draws no entropy"
        )),
        Err(MetadataOutcome::Bootstrapping),
        "the read at byte {start} held"
    );
    assert_eq!(
        volume.readiness(),
        State::Loading,
        "the read at byte {start} held: the refused request leaves the readiness word at the bootstrap's state"
    );
    for _ in 0..8 {
        tick(&mut volume, &control);
    }
    assert_eq!(
        (
            volume.metadata_outcome(),
            volume.readiness(),
            read_starts(&control)
        ),
        (
            MetadataOutcome::Bootstrapping,
            State::Loading,
            reads[..=held].to_vec()
        ),
        "the read at byte {start} held"
    );
    assert!(
        super::bootstrap_tests::writes(&control).is_empty(),
        "the read at byte {start} held: the refused request submits no write"
    );
    assert!(
        !storage.is_closed(),
        "the read at byte {start} held: the refused request leaves the storage's admission open"
    );
    control.release(token);
    assert_eq!(
        run(&mut volume, &control),
        MetadataOutcome::Unformatted,
        "the arm that held byte {start}"
    );
    for _ in 0..8 {
        tick(&mut volume, &control);
    }
    assert_eq!(
        (volume.metadata_outcome(), read_starts(&control)),
        (MetadataOutcome::Unformatted, reads.to_vec()),
        "the arm that held byte {start}"
    );
    assert!(
        super::bootstrap_tests::writes(&control).is_empty(),
        "the arm that held byte {start}"
    );
    assert!(
        *store.borrow() == before,
        "the arm that held byte {start}: the media is unchanged"
    );
    assert_eq!(
        volume.format_from(fixture_format),
        Ok(()),
        "the arm that held byte {start}"
    );
    assert_eq!(
        run(&mut volume, &control),
        MetadataOutcome::Open,
        "the arm that held byte {start}"
    );
    assert!(
        decoded_roots(&store, LAYOUT).iter().all(Option::is_some),
        "the arm that held byte {start}: both RESET roots decode on the media at the first `Open`"
    );
    assert!(
        !storage.is_closed(),
        "the arm that held byte {start}: the storage's admission is open at `Open`"
    );
    assert_eq!(
        volume.readiness(),
        State::Loaded,
        "the arm that held byte {start}: both RESET roots persisted, so the load is complete at `Open`"
    );
    assert_eq!(
        super::bootstrap_tests::writes(&control),
        [0, 4096],
        "the arm that held byte {start}: the two RESET writes, slot A's first"
    );
    for _ in 0..8 {
        tick(&mut volume, &control);
    }
    assert_eq!(
        super::bootstrap_tests::writes(&control),
        [0, 4096],
        "eight polls behind the first `Open` of the arm that held byte {start}, the two RESET writes alone"
    );
}
