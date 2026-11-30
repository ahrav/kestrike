//! The simulated disk models torn writes of a sealed 4096-byte metadata block by mixing old, new and garbage contents across eight 512-byte sectors.

use super::super::checkpoint::{PossiblyNamed, StagedCheckpoint};
use super::super::device::sim::{Event, Fault, Media, SimControl, media};
use super::super::device::{BlockWrite, CommandToken, DeviceStatus, Operation, PersistenceProfile};
use super::super::owner_fixture::{CHUNK_LEN, FIXTURE, PREFIX_UNITS, arena, storage_prefixed_as};
use super::super::publication_tests::publish;
use super::super::publish_tests::key;
use super::super::record::Crc32c;
use super::super::recovery::delta::{Block, BlockHole, decode};
use super::super::recovery::sealed_tests::{slot_images, unit_read};
use super::super::recovery::{
    Area, AreaRefusal, Layout, MetadataOutcome, Probe, Root, Slot, TileRefusal, Undecodable, probe,
    session_at,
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
use super::metadata::{JOURNAL, Target};
use super::suffix_rewrite_tests::{DELTA, LSN, delta_writes, session, tenure};
use super::volume_tests::storage as plain;
use super::warm::sim_tests::{PREFIX, storage as suffix_storage};
use crate::failover::records::{Layout as Slots, UNIT_ENTRIES};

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

fn block_at(store: &Media, start: u64) -> Vec<u8> {
    store.borrow()[start as usize..start as usize + IO_UNIT].to_vec()
}

fn land(control: &SimControl, token: CommandToken, seed: u64) -> Vec<u8> {
    let new = control
        .submitted(token)
        .expect("the write is pending with its bytes");
    control.fault(token, Fault::UnqualifiedLanding { seed });
    control.release(token);
    new
}

fn landed(control: &SimControl, token: CommandToken, seed: u64) -> Result<(), String> {
    match control.events().contains(&Event::Landed { token, seed }) {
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
    fn count(&mut self, bytes: &[u8], old: &[u8], new: &[u8], whole: bool) -> Result<(), String> {
        match (whole, bytes == new, bytes == old) {
            (true, true, _) => self.new += 1,
            (true, false, true) => self.old += 1,
            (false, false, _) => self.row += 1,
            other => return Err(format!("a decode that matches no image: {other:?}")),
        }
        Ok(())
    }
}

fn root_landing(seed: u64, second: bool, seen: &mut Seen) -> Result<(), String> {
    let store = media(MEDIA);
    let reset = |generation| {
        Root::reset(
            generation,
            crate::storage::TEST_CLOCK.encode(),
            crate::storage::TEST_FEED.encode(),
        )
    };
    place(&store, LAYOUT, FORMAT, &reset(5), Slot::A);
    place(&store, LAYOUT, FORMAT, &reset(4), Slot::B);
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
    let new = land(&control, token, seed);
    for _ in 0..4 {
        tick(&mut volume, &control);
    }
    if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
        return Err(format!(
            "the landing ended the bootstrap {:?}",
            volume.metadata_outcome()
        ));
    }
    landed(&control, token, seed)?;
    drop(volume);
    let profile = PersistenceProfile::derive(&facts(BUFFER)).expect("the facts derive");
    let area = Area::new(profile, LAYOUT.metadata_units, BlockWrite::Sealed).expect("sealed");
    let bytes = block_at(&store, start);
    let whole = match probe(Crc32c::detect(), &area, &bytes, slot, true) {
        Probe::Decoded(Ok(_)) => true,
        Probe::Decoded(Err(Undecodable::Invalid)) => false,
        other => return Err(format!("the slot reads {other:?}")),
    };
    seen.count(&bytes, &old, &new, whole)?;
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

fn unit_landing(seed: u64, unit: usize, seen: &mut Seen) -> Result<(), String> {
    let store = media(MEDIA);
    let images = slot_images();
    let tenure = session_at(3, 1);
    let held = tenure.get();
    let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
    let buffers = arena(16);
    let authority = ServingAuthority::fixture_under(tenure);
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
                })
            {
                return Err(format!("unit {at} ended {done:?}"));
            }
            continue;
        }
        let old = &images[0].1[unit][..];
        store.borrow_mut()[start as usize..start as usize + IO_UNIT].copy_from_slice(old);
        let expected = SLOTS
            .prefix_unit(0, at as u32)
            .map(|unit| unit * IO_UNIT as u64);
        if Some(start) != expected {
            return Err(format!("unit {at}'s write went to byte {start}"));
        }
        let new = land(&control, token, seed);
        for _ in 0..4 {
            tick(&mut volume, &control);
        }
        self::landed(&control, token, seed)?;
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
        &images[0].1[unit][..],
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

fn delta_landing(seed: u64, seen: &mut Seen) -> Result<(), String> {
    let storage = suffix_storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).expect("the fill publishes"));
    let mut write = None;
    for _ in 0..8 {
        tick(&mut dev.volume, &dev.control);
        let staged = (dev.volume.metadata.commands[JOURNAL].as_ref()).map(|command| command.target);
        if staged == Some(Target::Delta(LSN)) {
            write = delta_writes(&dev.control).last().copied();
            break;
        }
    }
    let (token, unit) = write.ok_or("the block of LSN 0 was not submitted")?;
    if unit != DELTA + LSN {
        return Err(format!("the block of LSN 0 went to unit {unit}"));
    }
    let start = unit * IO_UNIT as u64;
    let store = dev.control.shared_media();
    let old = block_at(&store, start);
    dev.control.hold(token);
    let new = land(&dev.control, token, seed);
    for _ in 0..4 {
        tick(&mut dev.volume, &dev.control);
    }
    landed(&dev.control, token, seed)?;
    drop(dev);
    let bytes = block_at(&store, start);
    let expected = Block {
        shard: shard(),
        session: session().get(),
        lsn: LSN,
    };
    let whole = match decode(
        Crc32c::detect(),
        expected,
        expected.session,
        &bytes,
        Vec::new(),
    ) {
        Ok(_) => true,
        Err(BlockHole::Header(_) | BlockHole::Chunk) => false,
        Err(other) => return Err(format!("the block reads {other:?}")),
    };
    seen.count(&bytes, &old, &new, whole)?;
    let roots = Layout {
        unit: 4096,
        metadata_units: PREFIX,
    };
    let held = decoded_roots(&store, roots).map(|root| root.map(|(_, root)| root.generation));
    if held != [Some(session().get()); 2] {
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

#[test]
fn after_each_seeded_landing_of_a_sealed_block_the_attach_opens_and_the_block_reads_old_new_or_its_row()
 {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (mut roots, mut units, mut blocks) = (Seen::default(), Seen::default(), Seen::default());
    for seed in SEEDS {
        for second in [false, true] {
            root_landing(seed, second, &mut roots)
                .unwrap_or_else(|failed| panic!("seed {seed:#x}, root write {second}: {failed}"));
        }
        for unit in 0..2 {
            unit_landing(seed, unit, &mut units).unwrap_or_else(|failed| {
                panic!("seed {seed:#x}, checkpoint unit {unit}: {failed}")
            });
        }
        delta_landing(seed, &mut blocks)
            .unwrap_or_else(|failed| panic!("seed {seed:#x}, delta block: {failed}"));
    }
    let landings = SEEDS.len() as u32;
    assert_eq!(roots.old + roots.new + roots.row, 2 * landings);
    assert_eq!(units.old + units.new + units.row, 2 * landings);
    assert_eq!(blocks.old + blocks.new + blocks.row, landings);
    for (seen, kind) in [(&roots, "root"), (&units, "unit"), (&blocks, "block")] {
        assert!(seen.row > 0, "{kind}: some landing is torn: {seen:?}");
        assert!(seen.new > 0, "{kind}: some landing is whole: {seen:?}");
    }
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

fn constructed(store: &Media, slot: Slot, edit: impl Fn(&mut [u8]), whole: bool) {
    place(
        store,
        LAYOUT,
        FORMAT,
        &Root::reset(
            3,
            crate::storage::TEST_CLOCK.encode(),
            crate::storage::TEST_FEED.encode(),
        ),
        slot,
    );
    let at = slot.block() as usize * 4096;
    let block = &mut store.borrow_mut()[at..at + 4096];
    edit(block);
    if whole {
        super::super::recovery::sealed_tests::reseal(block);
    }
}

fn another_version(block: &mut [u8]) {
    block[8..10].copy_from_slice(&0x8003u16.to_le_bytes());
}

fn another_layout(block: &mut [u8]) {
    block[16..24].copy_from_slice(&8u64.to_le_bytes());
}

fn cold(store: &Media) -> (MetadataOutcome, usize) {
    let (outcome, writes, _) = cold_faulting(store, None);
    (outcome, writes)
}

fn cold_faulting(
    store: &Media,
    fault: Option<(usize, Fault)>,
) -> (MetadataOutcome, usize, Vec<u64>) {
    let (arena, storage) = (root_arena(), plain(2));
    let (disk, control) = over(store);
    let mut volume = attach(&storage, &arena, disk);
    let mut faulted = false;
    for _ in 0..64 {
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
    (
        outcome,
        super::bootstrap_tests::writes(&control).len(),
        read_starts(&control),
    )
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
        let valid = |store: &Media| constructed(store, Slot::B, |_| {}, false);
        {
            let _facts = OneBlock::hold(BlockWrite::Sealed);
            let store = media(MEDIA);
            constructed(&store, Slot::A, edit, false);
            valid(&store);
            assert_eq!(
                cold(&store),
                (MetadataOutcome::Open, 2),
                "a torn root recovers"
            );
            let store = media(MEDIA);
            constructed(&store, Slot::A, edit, false);
            constructed(&store, Slot::B, edit, false);
            assert_eq!(
                cold(&store),
                (MetadataOutcome::Unformatted, 0),
                "two torn roots"
            );
            let store = media(MEDIA);
            constructed(&store, Slot::A, edit, true);
            valid(&store);
            assert_eq!(
                cold(&store),
                (beside_valid, 0),
                "a whole root beside a valid one"
            );
            let store = media(MEDIA);
            constructed(&store, Slot::A, edit, true);
            assert_eq!(cold(&store), (alone, 0), "a whole root alone");
        }
        let store = media(MEDIA);
        constructed(&store, Slot::A, edit, false);
        valid(&store);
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

fn wide_root(unit: u32, other_version: bool, slot: Slot) -> Vec<u8> {
    let wide = Layout {
        unit,
        metadata_units: if unit == 12_288 { 18 } else { 16 },
    };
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

fn planted(at: usize, block: &[u8]) -> Media {
    let store = media(MEDIA);
    store.borrow_mut()[at..at + block.len()].copy_from_slice(block);
    store
}

const CANDIDATES: [u64; 3] = [8192, 12_288, 16_384];

fn refusals(other_version: bool, slot: Slot) -> MetadataOutcome {
    match other_version {
        false => MetadataOutcome::FormatMismatch,
        true => MetadataOutcome::ForeignFormat {
            slot,
            version: 0x8003,
        },
    }
}

const FAILS: [Fault; 2] = [
    Fault::Status(DeviceStatus::Kernel(-5)),
    Fault::Short { units: 0 },
];

#[test]
fn a_root_of_a_larger_unit_on_a_sealed_area_is_read_at_its_recorded_size_and_judged_by_its_whole_checksum()
 {
    let valid = |store: &Media| constructed(store, Slot::A, |_| {}, false);
    for unit in [8192u32, 12_288, 16_384] {
        let pieces = u64::from(unit / 4096);
        let peer = u64::from(unit);
        let others: Vec<u64> = CANDIDATES.into_iter().filter(|&at| at != peer).collect();
        for other_version in [false, true] {
            let block = wide_root(unit, other_version, Slot::A);
            let case = format!("unit {unit}, another version {other_version}");
            let beside = match other_version {
                false => MetadataOutcome::FormatMismatch,
                true => MetadataOutcome::Unsupported {
                    slot: Slot::B,
                    version: 0x8003,
                },
            };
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
                assert_eq!((outcome, writes), (beside, 0), "{case}: whole in slot B");
                let slot_b: Vec<u64> = (1..=pieces).map(|piece| piece * 4096).collect();
                assert_eq!(reads, [&[0][..], &slot_b[..]].concat(), "{case}");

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
                    [&slot_a[..], &[peer], &others[..]].concat(),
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
            let (_, writes, reads) = cold_faulting(&planted(0, &block), None);
            assert_eq!((writes, reads), (0, vec![0, 4096]), "{case}: atomic area");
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
                for (nth, fault) in [(first, FAILS[0]), (first + 1, FAILS[1])] {
                    let (outcome, writes, _) = cold_faulting(&store, Some((nth, fault)));
                    assert_eq!(
                        (outcome, writes),
                        (MetadataOutcome::SlotUnreadable { slot: Slot::B }, 0),
                        "{case}: {fault:?} on slot B of the longer layout"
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
    let mut past = wide_root(16_384, false, Slot::A);
    past[12..16].copy_from_slice(&32_768u32.to_le_bytes());
    let (outcome, writes, reads) = cold_faulting(&planted(0, &past), None);
    assert_eq!((outcome, writes), (MetadataOutcome::Unformatted, 0));
    assert_eq!(
        reads,
        [&[0, 4096][..], &CANDIDATES[..]].concat(),
        "a recorded unit past the root area is judged on the bytes held"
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
    assert_eq!(reads, [&[0, 4096][..], &CANDIDATES[..]].concat(), "blank");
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
