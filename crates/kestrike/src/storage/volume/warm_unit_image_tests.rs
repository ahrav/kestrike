//! `WarmSource::with_units` serves matching slot windows from the image, and the device serves the rest.

use super::super::super::super::checkpoint::{PossiblyNamed, StagedCheckpoint};
use super::super::super::super::device::BlockWrite;
use super::super::super::super::device::sim::Media;
use super::super::super::super::ledger::EngineBudget;
use super::super::super::super::publish_tests::key;
use super::super::super::super::readiness::State;
use super::super::super::super::record::Crc32c;
use super::super::super::super::recovery::CaptureEntry;
use super::super::super::super::recovery::checkpoint::Checkpoint;
use super::super::super::super::store_tests::shard;
use super::super::super::super::volume_fixture::{OneBlock, fenced};
use super::super::super::super::{IO_UNIT, MetadataOutcome};
use super::super::WarmSource;
use super::super::tests::{live, resident, root_probes, served, units, writes};
use super::{checkpointed, load, manifest, prefix_reads, relaunch_sourced, root_reads};
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, NamedCheckpoint};

fn unit_at(named: NamedCheckpoint, layout: Layout, unit: u32) -> u64 {
    let first = FIRST_SLOT_UNIT + u64::from(named.slot) * u64::from(layout.slot_units);
    (first + u64::from(unit)) * IO_UNIT as u64
}

fn image_of(store: &Media, named: NamedCheckpoint, layout: Layout) -> Vec<u8> {
    let start = unit_at(named, layout, 0) as usize;
    store.borrow()[start..start + named.units as usize * IO_UNIT].to_vec()
}

fn read_of(named: NamedCheckpoint, layout: Layout, unit: u32) -> (u64, u32) {
    (unit_at(named, layout, unit), IO_UNIT as u32)
}

/// `slot_reads_over` returns device reads past the root area and checks the sourced load against the device-only
/// recovery results.
fn slot_reads_over(
    store: &Media,
    checkpoint: (&[CaptureEntry], NamedCheckpoint, Layout),
    writer: (u64, u64),
    image: Vec<u8>,
) -> Vec<(u64, u32)> {
    slot_reads_under(BlockWrite::Atomic, store, checkpoint, writer, image)
}

fn slot_reads_under(
    write: BlockWrite,
    store: &Media,
    (entries, named, layout): (&[CaptureEntry], NamedCheckpoint, Layout),
    writer: (u64, u64),
    image: Vec<u8>,
) -> Vec<(u64, u32)> {
    assert_eq!(entries.len(), 3);
    assert_eq!(named.units, 2, "unit 0 and one data unit");
    relaunch_sourced(
        store,
        1,
        |session| {
            let record = manifest(named, 0, &[], session.generation().get());
            WarmSource::new(&record, layout, session, &fenced(&[]))
                .map(|source| source.with_units(image))
        },
        |storage, volume, control| {
            assert_eq!(volume.metadata.area.block_write(), write);
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(volume.readiness(), State::Loaded);
            assert_eq!(writes(control), 0);
            assert_eq!(root_reads(control), root_probes(volume));
            let reads = prefix_reads(control);
            assert_eq!(units(storage), writer);
            assert_eq!(resident(storage), entries.len());
            let report = volume.recovery_report().warm;
            assert_eq!(
                (
                    report.installed,
                    report.omitted,
                    report.failed_units,
                    report.unread_units
                ),
                (3, 0, 0, 0)
            );
            live(storage, volume);
            for n in 1..=3 {
                assert_eq!(
                    served(storage, volume, control, n),
                    [&key(n)[..4], &[n; 40][..]].concat()
                );
            }
            reads
        },
    )
}

#[test]
fn an_image_of_the_named_units_serves_every_slot_window_and_the_device_reads_no_unit() {
    let (store, entries, named, layout, _, writer) = checkpointed(3);
    let image = image_of(&store, named, layout);
    let reads = slot_reads_over(&store, (&entries, named, layout), writer, image);
    assert_eq!(reads, []);
}

/// A changed byte in unit 1's header or payload, or an image ending inside unit 1, sends unit 1's window to the
/// device and leaves unit 0 to the image.
#[test]
fn a_changed_byte_or_a_cut_in_an_image_sends_its_window_to_the_device() {
    let (store, entries, named, layout, _, writer) = checkpointed(3);
    let whole = image_of(&store, named, layout);
    let mut images = Vec::new();
    for at in [IO_UNIT + 9, IO_UNIT + 2000, 2 * IO_UNIT - 1] {
        let mut image = whole.clone();
        image[at] ^= 0x40;
        images.push(image);
    }
    images.push(whole[..IO_UNIT + 100].to_vec());
    images.push(whole[..2 * IO_UNIT - 1].to_vec());
    for image in images {
        let reads = slot_reads_over(&store, (&entries, named, layout), writer, image);
        assert_eq!(reads, [read_of(named, layout, 1)]);
    }
}

/// Units staged under another capture number, and the named units in swapped positions, pass their own crcs and
/// fail the expected unit's identity, so the device reads both units.
#[test]
fn whole_units_of_another_capture_or_another_position_yield_no_window() {
    let (store, entries, named, layout, session, writer) = checkpointed(3);
    let mut possible = PossiblyNamed::new((shard(), session), layout, None);
    let other = Checkpoint {
        shard: shard(),
        session,
        capture: named.capture - 1,
    };
    let stage = StagedCheckpoint::new(
        (Crc32c::detect(), BlockWrite::Atomic),
        &mut possible,
        (other, &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    assert_eq!(stage.units().len(), named.units as usize);
    let another: Vec<u8> = stage
        .units()
        .iter()
        .flat_map(|unit| unit.to_vec())
        .collect();
    let whole = image_of(&store, named, layout);
    let swapped = [&whole[IO_UNIT..], &whole[..IO_UNIT]].concat();
    for image in [another, swapped] {
        let reads = slot_reads_over(&store, (&entries, named, layout), writer, image);
        assert_eq!(
            reads,
            [read_of(named, layout, 0), read_of(named, layout, 1)]
        );
    }
}

#[test]
fn an_empty_image_yields_no_window() {
    let (store, entries, named, layout, _, writer) = checkpointed(3);
    let reads = slot_reads_over(&store, (&entries, named, layout), writer, Vec::new());
    assert_eq!(
        reads,
        [read_of(named, layout, 0), read_of(named, layout, 1)]
    );
}

#[test]
fn on_a_sealed_area_an_image_serves_its_windows_and_a_changed_byte_sends_one_to_the_device() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, entries, named, layout, _, writer) = checkpointed(3);
    let checkpoint = (&entries[..], named, layout);
    let whole = image_of(&store, named, layout);
    let reads = slot_reads_under(
        BlockWrite::Sealed,
        &store,
        checkpoint,
        writer,
        whole.clone(),
    );
    assert_eq!(reads, []);
    let mut changed = whole;
    changed[IO_UNIT + 2000] ^= 0x40;
    let reads = slot_reads_under(BlockWrite::Sealed, &store, checkpoint, writer, changed);
    assert_eq!(reads, [read_of(named, layout, 1)]);
}

/// The sourced load recovers unit 1 from the image despite damage to that unit on the medium; the device-only load
/// of the same media reads the unit and loses its entries.
#[test]
fn a_window_the_image_serves_leaves_damage_to_its_unit_on_the_medium_unobserved() {
    let (store, entries, named, layout, _, writer) = checkpointed(3);
    let image = image_of(&store, named, layout);
    let at = unit_at(named, layout, 1) as usize;
    store.borrow_mut()[at + 2000] ^= 0x40;
    let reads = slot_reads_over(&store, (&entries, named, layout), writer, image);
    assert_eq!(reads, []);
    relaunch_sourced(
        &store,
        1,
        |session| {
            let record = manifest(named, 0, &[], session.generation().get());
            WarmSource::new(&record, layout, session, &fenced(&[]))
        },
        |_, volume, control| {
            load(volume, control);
            assert_eq!(prefix_reads(control).len(), 2);
            let report = volume.recovery_report().warm;
            assert_eq!((report.installed, report.failed_units), (0, 1));
        },
    );
}
