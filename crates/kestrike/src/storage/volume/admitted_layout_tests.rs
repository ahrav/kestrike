//! A checkpoint unit and a suffix block take their device address from a layout alone, and a reservation holds a
//! slot number. After a warm attach the volume therefore admits one layout for those writes
//! (`Volume::admits_layout`): the layout the load read the named slot and the suffix blocks under. A write under
//! another layout over the same metadata units can land on a unit of the named checkpoint or of another slot. After
//! a cold attach the volume admits every layout over its metadata prefix, and these cases leave that rule as it is.
//!
//! Each history is a cold first tenure that writes its checkpoint into slot 0 under a layout of three four-unit
//! slots, and a warm successor that loads it. Slot `k` holds prefix units `9 + 4k` to `12 + 4k`, and the delta
//! region starts at unit 21. A layout of three two-unit slots over the same metadata units maps unit 0 of its slot
//! 1 to prefix unit 11, a unit of the named slot 0, and starts its delta region at unit 15, a unit of slot 1.
//!
//! Each case checks which commands the device accepted inside the metadata prefix and reads the prefix's bytes.
//! Its control runs the same steps under the loaded layout.

use super::super::sim_tests::{PREFIX, storage};
use super::super::tests::{live, tick};
use super::entry_cap::{BOUNDS, ENTRIES, First, first_tenure, layout};
use crate::failover::records::{Layout, NamedCheckpoint, ShardRecord, Suffix, UNIT_ENTRIES};
use crate::storage::checkpoint::{Checkpoint, PossiblyNamed, StagedCheckpoint};
use crate::storage::device::sim::{Captured, Media};
use crate::storage::device::{BufferArena, Operation};
use crate::storage::ledger::EngineBudget;
use crate::storage::record::Crc32c;
use crate::storage::recovery::capture_tests::entry;
use crate::storage::recovery::delta::{Record, blocks};
use crate::storage::recovery::session_at;
use crate::storage::store::Key as StoreKey;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume::checkpoint::{UnitDone, UnitRefused};
use crate::storage::volume_fixture::{Device, arena_with, attach_under, fenced};
use crate::storage::{IO_UNIT, MetadataOutcome, ServingAuthority, Storage, WarmSource};

/// After staging or sealing a block, 64 ticks cover command submission and completion.
const TICKS: usize = 64;

fn four_unit_layout() -> Layout {
    ENTRIES.with(|entries| entries.set(3 * UNIT_ENTRIES as u32));
    let loaded = layout();
    assert_eq!(
        (loaded.slots, loaded.slot_units, loaded.check_floor()),
        (3, 4, Ok(())),
        "premise: the loaded layout holds three slots of four units"
    );
    loaded
}

fn two_unit_layout(loaded: Layout) -> Layout {
    let narrow = Layout {
        slot_units: 2,
        entries: UNIT_ENTRIES as u32,
        ..loaded
    };
    assert_eq!(
        narrow.check_floor(),
        Ok(()),
        "premise: the two-unit layout is one a volume record can hold"
    );
    narrow
}

/// The warm successor on `medium` bumps `E` and uses the stored record and [`layout`] to attach `storage`'s volume,
/// which loads to `Open` and reaches `Live`. `successor` returns the device and the checkpoint the shard record names.
fn successor<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
    (records, medium): (&Shared, &Media),
) -> (Device<'s, 'a>, NamedCheckpoint) {
    let mut host = client(records);
    let read = host
        .read::<ShardRecord>(StoreKey::Shard(shard()))
        .expect("premise: the shard record reads");
    host.bump(&read)
        .expect("premise: the successor's bump of E");
    let read = host
        .read::<ShardRecord>(StoreKey::Shard(shard()))
        .expect("premise: the shard record reads");
    let mut authority = ServingAuthority::fixture_under(session_at(3, 4));
    authority.warm =
        WarmSource::new(read.value(), layout(), authority.session(), &fenced(&[])).map(Box::new);
    assert!(
        authority.warm.is_some(),
        "premise: the record mints a warm source"
    );
    let (mut volume, control) =
        attach_under(storage, buffers, medium, authority).expect("premise: the warm attach");
    for _ in 0..1024 {
        if !volume.readiness().initializing() {
            break;
        }
        tick(&mut volume, &control);
    }
    assert_eq!(
        volume.metadata_outcome(),
        MetadataOutcome::Open,
        "premise: the warm load ends Open"
    );
    live(storage, &mut volume);
    let named = (read.value().checkpoint).expect("premise: the record names a checkpoint");
    assert_eq!(named.slot, 0, "premise: the record names slot 0");
    (Device { volume, control }, named)
}

/// `prefix_units` returns the prefix unit indices for `operation` commands the device accepted since the last
/// capture clear.
fn prefix_units(dev: &Device<'_, '_>, operation: Operation) -> Vec<u64> {
    let capture = dev.control.capture();
    assert!(
        !capture.overflow,
        "premise: the capture holds every device event"
    );
    let unit = IO_UNIT as u64;
    (capture.events.iter())
        .filter_map(|event| match event {
            Captured::Submitted {
                operation: accepted,
                device,
                ..
            } if *accepted == operation && device.start() < PREFIX * unit => {
                Some(device.start() / unit)
            }
            _ => None,
        })
        .collect()
}

fn prefix_bytes(medium: &Media, units: std::ops::Range<u64>) -> Vec<u8> {
    let bytes = units.start as usize * IO_UNIT..units.end as usize * IO_UNIT;
    medium.borrow()[bytes].to_vec()
}

fn staged(
    possible: &mut PossiblyNamed,
    (shard, session): (crate::net::ownership::Shard, u64),
) -> StagedCheckpoint {
    let entries: Vec<_> = (0..3).map(|at| entry(at, 2, 8 * at as u64)).collect();
    let checkpoint = Checkpoint {
        shard,
        session,
        capture: 7,
    };
    let seal = (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic);
    StagedCheckpoint::new(
        seal,
        possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .expect("premise: the stage reserves a slot")
}

#[derive(Debug, PartialEq, Eq)]
struct Staged {
    staged: Result<(), UnitRefused>,
    ended: Option<UnitDone>,
    /// The tuple lists accepted prefix units in `(writes, reads)` order.
    accepted: (Vec<u64>, Vec<u64>),
    /// `named_kept` compares prefix units 9 through 12 of named slot 0 with their pre-command contents.
    named_kept: bool,
    marked_written: bool,
}

fn unit_command(over: Layout, read_back: bool) -> Staged {
    let loaded = four_unit_layout();
    let (records, medium, _) = first_tenure(3, First::default());
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut dev, named) = successor(&storage, &buffers, (&records, &medium));
    let pair = dev.pair();
    let slot_zero = 9..loaded
        .prefix_unit(1, 0)
        .expect("premise: the layout holds slot 1");
    let before = prefix_bytes(&medium, slot_zero.clone());
    let mut possible = PossiblyNamed::new(pair, over, Some(named));
    let mut stage = staged(&mut possible, pair);
    assert_eq!(stage.slot(), 1, "premise: the stage reserves slot 1");
    dev.control.clear_capture();
    let staged = if read_back {
        dev.volume.stage_unit_read(&possible, (1, 0))
    } else {
        dev.volume.stage_unit_write(&possible, &mut stage, 0)
    };
    let ended = (0..TICKS).find_map(|_| {
        tick(&mut dev.volume, &dev.control);
        dev.volume.take_unit()
    });
    let accepted = (
        prefix_units(&dev, Operation::Write),
        prefix_units(&dev, Operation::Read),
    );
    stage.abandon(&mut possible);
    Staged {
        staged,
        ended,
        accepted,
        named_kept: prefix_bytes(&medium, slot_zero) == before,
        marked_written: !possible.quarantined().is_empty(),
    }
}

fn layouts() -> (Layout, Layout) {
    let loaded = four_unit_layout();
    let narrow = two_unit_layout(loaded);
    assert_eq!(
        (narrow.prefix_unit(1, 0), loaded.prefix_unit(1, 0)),
        (Some(11), Some(13)),
        "premise: the two-unit layout maps unit 0 of slot 1 into the loaded layout's slot 0, units 9 to 12"
    );
    (loaded, narrow)
}

/// A unit's address comes from its set's layout, so the volume stages a unit write only under the layout its warm
/// load read.
#[test]
fn a_set_under_another_layout_than_the_warm_load_read_stages_no_unit_write() {
    let (loaded, narrow) = layouts();
    assert_eq!(
        unit_command(narrow, false),
        Staged {
            staged: Err(UnitRefused::Layout),
            ended: None,
            accepted: (Vec::new(), Vec::new()),
            named_kept: true,
            marked_written: false,
        },
        "the write of a unit the two-unit layout places at prefix unit 11, in the named slot"
    );
    assert_eq!(
        unit_command(loaded, false),
        Staged {
            staged: Ok(()),
            ended: Some(UnitDone::Written { slot: 1, unit: 0 }),
            accepted: (vec![13], Vec::new()),
            named_kept: true,
            marked_written: true,
        },
        "the control: the same write under the loaded layout lands in slot 1"
    );
}

/// A read-back verifies the bytes at the address its set's layout gives, so the volume stages it only under the
/// layout its warm load read.
#[test]
fn a_set_under_another_layout_than_the_warm_load_read_stages_no_read_back() {
    let (loaded, narrow) = layouts();
    assert_eq!(
        unit_command(narrow, true),
        Staged {
            staged: Err(UnitRefused::Layout),
            ended: None,
            accepted: (Vec::new(), Vec::new()),
            named_kept: true,
            marked_written: false,
        },
        "the read-back of a unit the two-unit layout places at prefix unit 11, in the named slot"
    );
    assert_eq!(
        unit_command(loaded, true),
        Staged {
            staged: Ok(()),
            ended: Some(UnitDone::Read { slot: 1, unit: 0 }),
            accepted: (Vec::new(), vec![13]),
            named_kept: true,
            marked_written: false,
        },
        "the control: the same read-back under the loaded layout reads slot 1"
    );
}

/// What the delta writer did with the one sealed block of a log.
#[derive(Debug, PartialEq, Eq)]
struct Drained {
    outcome: MetadataOutcome,
    /// The prefix units of the writes the device accepted after the block sealed.
    written: Vec<u64>,
    /// Whether the block still waits for its write.
    pending: bool,
    /// Whether the three checkpoint slots of the loaded layout hold the bytes they held when the block sealed.
    slots_kept: bool,
}

/// The successor's log opens over `over` at LSN `start` under the volume's own pair, so the pair check passes and
/// the layout alone decides the block's write.
fn drained(over: Layout, start: u64) -> Drained {
    let loaded = four_unit_layout();
    let (records, medium, _) = first_tenure(3, First::default());
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut dev, _) = successor(&storage, &buffers, (&records, &medium));
    let (shard, session) = dev.pair();
    let own = Suffix {
        session,
        start,
        certified: start,
        end: start + BOUNDS.step,
    };
    let sealed = storage.with_suffix(|log| {
        let opened = log.open(
            (Crc32c::detect(), shard),
            (BOUNDS.limits, &over),
            own,
            start,
        );
        let recorded = log.append(0, &Record::Insert(entry(60, 2, 480))).is_ok();
        log.seal_cut();
        opened && recorded && log.pending()
    });
    assert_eq!(
        sealed,
        Ok(true),
        "premise: the log opens and holds one sealed block"
    );
    let slots = 9..loaded.units - blocks(&loaded);
    let before = prefix_bytes(&medium, slots.clone());
    dev.control.clear_capture();
    for _ in 0..TICKS {
        tick(&mut dev.volume, &dev.control);
    }
    Drained {
        outcome: dev.volume.metadata_outcome(),
        written: prefix_units(&dev, Operation::Write),
        pending: storage.with_suffix(|log| log.pending()) == Ok(true),
        slots_kept: prefix_bytes(&medium, slots) == before,
    }
}

/// A log maps each block to a prefix unit by the layout it opened over, so the delta writer writes a block only
/// of a log opened over the layout the warm load read.
#[test]
fn a_log_opened_over_another_layout_than_the_warm_load_read_has_no_block_written() {
    let loaded = four_unit_layout();
    let narrow = two_unit_layout(loaded);
    let first = |layout: &Layout| layout.units - blocks(layout);
    // LSN `blocks(&narrow)` wraps to offset 0 in the two-unit layout's delta region.
    let start = blocks(&narrow);
    assert_eq!(
        (first(&narrow), loaded.prefix_unit(1, 0), first(&loaded)),
        (15, Some(13), 21),
        "premise: the two-unit layout's delta region starts inside the loaded layout's slot 1, units 13 to 16"
    );
    assert_eq!(
        drained(narrow, start),
        Drained {
            outcome: MetadataOutcome::MetadataFailed,
            written: Vec::new(),
            pending: true,
            slots_kept: true,
        },
        "the block of a log over the two-unit layout, which that layout places at prefix unit 15"
    );
    assert_eq!(
        drained(loaded, start),
        Drained {
            outcome: MetadataOutcome::Open,
            written: vec![first(&loaded) + start % blocks(&loaded)],
            pending: false,
            slots_kept: true,
        },
        "the control: the same block of a log over the loaded layout lands in its delta region"
    );
}
