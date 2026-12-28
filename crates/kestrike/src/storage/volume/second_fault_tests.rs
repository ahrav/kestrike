//! `tear_at` persists a sector prefix of the pending write at one device offset and drops that command.
//! `later_start` treats the first `Unformatted` outcome as a request to format and returns any format refusal.

use super::super::super::device::Operation;
use super::super::super::device::sim::{Media, media};
use super::super::super::recovery::MetadataOutcome;
use super::super::super::volume_fixture::MEDIA;
use super::super::bootstrap_tests::{arena, attach, over, run, submitted, writes};
use super::super::volume_tests::storage as plain;

const SECTOR: usize = 512;

const TEARS: [usize; 2] = [1, 7];

fn plant(store: &Media, start: u64, bytes: &[u8], sectors: usize) {
    let n = sectors * SECTOR;
    assert!(
        n < bytes.len(),
        "a tear leaves a sector of the previous image"
    );
    let at = start as usize;
    store.borrow_mut()[at..at + n].copy_from_slice(&bytes[..n]);
}

fn step(
    volume: &mut crate::storage::volume_fixture::TestVolume<'_, '_>,
    control: &crate::storage::device::sim::SimControl,
) {
    control.tick(64);
    let mut out = Vec::with_capacity(16);
    let _ = volume.poll_storage(0, &mut out);
}

fn tear_at(store: &Media, target: u64, sectors: usize) -> Result<(), MetadataOutcome> {
    let storage = plain(2);
    let arena = arena();
    let (disk, control) = over(store);
    let mut volume = attach(&storage, &arena, disk);
    let mut asked = false;
    for _ in 0..64 {
        let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
        if volume.metadata_outcome() == MetadataOutcome::Unformatted && !asked {
            volume.format().expect("the start can ask for a format");
            asked = true;
            let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
        }
        if let Some(&(token, _)) = submitted(&control, Operation::Write)
            .iter()
            .find(|&&(_, at)| at == target)
        {
            let bytes = control.submitted(token).expect("the pending write's bytes");
            control.hold(token);
            plant(store, target, &bytes, sectors);
            control.drop_pending();
            drop(volume);
            return Ok(());
        }
        let outcome = volume.metadata_outcome();
        if outcome != MetadataOutcome::Bootstrapping && outcome != MetadataOutcome::Unformatted {
            drop(volume);
            return Err(outcome);
        }
        control.tick(64);
    }
    Err(MetadataOutcome::Bootstrapping)
}

fn later_start(store: &Media) -> MetadataOutcome {
    let storage = plain(2);
    let arena = arena();
    let (disk, control) = over(store);
    let mut volume = attach(&storage, &arena, disk);
    let mut asked = false;
    for _ in 0..64 {
        let outcome = volume.metadata_outcome();
        if outcome == MetadataOutcome::Unformatted && !asked {
            match volume.format() {
                Ok(()) => asked = true,
                Err(refused) => return refused,
            }
        } else if outcome != MetadataOutcome::Bootstrapping {
            return outcome;
        }
        step(&mut volume, &control);
    }
    volume.metadata_outcome()
}

fn formatted() -> Media {
    let store = media(MEDIA);
    let storage = plain(2);
    let arena = arena();
    let (disk, control) = over(&store);
    let mut volume = attach(&storage, &arena, disk);
    assert_eq!(run(&mut volume, &control), MetadataOutcome::Unformatted);
    volume.format().expect("a blank volume formats");
    assert_eq!(run(&mut volume, &control), MetadataOutcome::Open);
    drop(volume);
    store
}

fn blank_writes() -> Vec<u64> {
    let store = media(MEDIA);
    let storage = plain(2);
    let arena = arena();
    let (disk, control) = over(&store);
    let mut volume = attach(&storage, &arena, disk);
    assert_eq!(run(&mut volume, &control), MetadataOutcome::Unformatted);
    volume.format().expect("a blank volume formats");
    assert_eq!(run(&mut volume, &control), MetadataOutcome::Open);
    writes(&control)
}

fn cold_writes() -> Vec<u64> {
    let store = formatted();
    let storage = plain(2);
    let arena = arena();
    let (disk, control) = over(&store);
    let mut volume = attach(&storage, &arena, disk);
    assert_eq!(run(&mut volume, &control), MetadataOutcome::Open);
    writes(&control)
}

fn pair(store: &Media, target: u64, sectors: usize) -> (bool, MetadataOutcome) {
    let first = tear_at(store, target, sectors);
    assert_eq!(first, Ok(()), "offset {target} sectors {sectors}");
    let second = tear_at(store, target, sectors);
    let tore = second.is_ok();
    let third = later_start(store);
    (tore, third)
}

fn ended(outcome: MetadataOutcome) -> bool {
    !matches!(outcome, MetadataOutcome::Bootstrapping)
}

#[test]
fn a_torn_first_format_write_and_the_same_offset_on_the_next_start_end_at_a_named_outcome() {
    let starts = blank_writes();
    assert!(!starts.is_empty(), "a first format submits a root write");
    let mut pairs = 0_u32;
    let mut rows = Vec::new();
    for &target in &starts {
        for sectors in TEARS {
            let store = media(MEDIA);
            let (tore, third) = pair(&store, target, sectors);
            pairs += 1;
            rows.push((target, sectors, tore, third));
        }
    }
    let stuck: Vec<_> = rows.iter().filter(|row| !ended(row.3)).cloned().collect();
    assert!(
        stuck.is_empty(),
        "{pairs} first-format pairs, stuck in Bootstrapping: {stuck:?}"
    );
    assert_eq!(pairs, (starts.len() * TEARS.len()) as u32);
    eprintln!("first-format pairs {pairs} starts {starts:?} rows {rows:?}");
}

#[test]
fn a_torn_reset_write_over_a_used_volume_and_the_same_offset_on_the_next_start_end_at_a_named_outcome()
 {
    let starts = cold_writes();
    assert!(
        !starts.is_empty(),
        "a cold open over a formatted volume submits a RESET write"
    );
    let mut pairs = 0_u32;
    let mut rows = Vec::new();
    for &target in &starts {
        for sectors in TEARS {
            let store = formatted();
            let (tore, third) = pair(&store, target, sectors);
            pairs += 1;
            rows.push((target, sectors, tore, third));
        }
    }
    let stuck: Vec<_> = rows.iter().filter(|row| !ended(row.3)).cloned().collect();
    assert!(
        stuck.is_empty(),
        "{pairs} cold-open pairs, stuck in Bootstrapping: {stuck:?}"
    );
    assert_eq!(pairs, (starts.len() * TEARS.len()) as u32);
    eprintln!("cold-open pairs {pairs} starts {starts:?} rows {rows:?}");
}

fn checkpoint_storage()
-> crate::storage::owner::Storage<crate::storage::test_platform::TestPlatform> {
    super::super::journal_tests::prefixed_storage_with(|volume| {
        volume.metadata_commands = 2;
        volume.write_join = 16_384;
    })
}

fn four_entries() -> Vec<crate::storage::recovery::CaptureEntry> {
    let rows = crate::failover::records::UNIT_ENTRIES as usize;
    (0..2 * rows + 1)
        .map(|at| super::super::super::checkpoint::tests::entry(at, 2, 8 * at as u64))
        .collect()
}

fn stage_four(
    dev: &crate::storage::volume_fixture::Device<'_, '_>,
) -> (
    crate::storage::checkpoint::PossiblyNamed,
    crate::storage::checkpoint::StagedCheckpoint,
) {
    let layout = super::super::placement_tests::test_layout();
    let session = dev.volume.session();
    let mut possible = crate::storage::checkpoint::PossiblyNamed::new(
        (crate::storage::store_tests::shard(), session),
        layout,
        None,
    );
    let entries = four_entries();
    let checkpoint = crate::storage::checkpoint::Checkpoint {
        shard: crate::storage::store_tests::shard(),
        session,
        capture: 2,
    };
    let staged = crate::storage::checkpoint::StagedCheckpoint::new(
        (
            crate::storage::record::Crc32c::detect(),
            dev.volume.metadata.area.block_write(),
        ),
        &mut possible,
        (checkpoint, &entries),
        &crate::storage::EngineBudget::unlimited(),
    )
    .expect("the stage reserves a slot");
    (possible, staged)
}

#[test]
fn a_last_sector_torn_before_the_store_names_the_slot_is_unverified_and_a_later_read_of_the_torn_unit_does_not_verify()
 {
    use super::super::bootstrap_tests::submitted;
    use super::super::journal_tests::poll;
    use super::super::placement_tests::{finish, finish_for};
    use crate::storage::UnitDone;
    use crate::storage::device::Operation;
    use crate::storage::device::sim::Fault;

    let storage = checkpoint_storage();
    let buffers = super::super::bootstrap_tests::arena_maintaining(2, 16_384);
    let mut dev = super::super::placement_tests::tenure_volume(&storage, &buffers);
    let (possible, mut stage) = stage_four(&dev);
    let slot = stage.slot();
    dev.volume
        .stage_unit_run(&possible, &mut stage, (0, 4))
        .expect("the run is admitted");
    poll(&mut dev);
    let (token, at) = *submitted(&dev.control, Operation::Write).last().unwrap();
    dev.control.fault(token, Fault::TornWrite { sectors: 31 });
    let done = finish(&mut dev);
    assert_eq!(
        done,
        UnitDone::Failed {
            slot,
            unit: 0,
            count: 4,
        },
        "the run whose last sector did not land fails whole"
    );
    assert!(
        !stage.verified(),
        "an unverified stage is not a slot the store names"
    );
    let end = at as usize + 16_384;
    let image = dev.control.device(0, end);
    let head = at as usize;
    assert_eq!(
        &image[head..head + 512],
        &stage.units()[0][..512],
        "the first sector of the torn run landed"
    );
    assert!(
        image[head..head + 512].iter().any(|byte| *byte != 0),
        "the landed sector is the stage's header, not the blank image"
    );

    let storage = checkpoint_storage();
    let buffers = super::super::bootstrap_tests::arena_maintaining(2, 16_384);
    let mut dev = super::super::placement_tests::tenure_volume(&storage, &buffers);
    let (possible, mut stage) = stage_four(&dev);
    let slot = stage.slot();
    dev.volume
        .stage_unit_run(&possible, &mut stage, (0, 4))
        .unwrap();
    assert_eq!(
        finish(&mut dev),
        UnitDone::Written {
            slot,
            unit: 0,
            count: 4,
        }
    );
    dev.volume
        .stage_unit_read_run(&possible, (slot, 0), 4)
        .unwrap();
    assert!(matches!(
        finish_for(&mut dev, &mut stage),
        UnitDone::Read {
            slot: read_slot,
            unit: 0,
            count: 4,
        } if read_slot == slot
    ));
    assert!(stage.verified(), "the whole run read back");
    let layout = super::super::placement_tests::test_layout();
    let start = (crate::failover::records::FIRST_SLOT_UNIT
        + u64::from(slot) * u64::from(layout.slot_units))
        * crate::storage::IO_UNIT as u64;
    let last = start + 16_384 - 512;
    dev.control.damage(last, 512);
    dev.control.clear_capture();
    dev.volume.stage_unit_read(&possible, (slot, 3)).unwrap();
    poll(&mut dev);
    let (read, _) = *submitted(&dev.control, Operation::Read).last().unwrap();
    dev.control
        .fault(read, Fault::PartialReadFailure { sectors: 0 });
    let cut = finish_for(&mut dev, &mut stage);
    assert!(
        !matches!(cut, UnitDone::Read { .. }),
        "a cut read is not a completed read of the slot: {cut:?}"
    );
    dev.volume.stage_unit_read(&possible, (slot, 3)).unwrap();
    let again = finish_for(&mut dev, &mut stage);
    assert!(
        matches!(again, UnitDone::Read { unit: 3, .. }),
        "the next read completes: {again:?}"
    );
    assert!(
        !stage.unit_verified(3),
        "the last unit, torn in its last sector, is not verified"
    );
    eprintln!("checkpoint cuts 2");
}
