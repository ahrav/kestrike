//! A checkpoint unit and a suffix block take their device address from a layout alone, and a reservation holds a
//! slot number. The volume therefore admits one layout for those writes (`Volume::admits_layout`): the layout its
//! attach bound, which is the layout of the volume record the tenure's restart, takeover or fresh activation
//! judged, and the layout a warm load reads the named slot and the suffix blocks under. A write under another
//! layout over the same metadata units can land on a unit of the named checkpoint or of another slot. A volume
//! whose attach bound no layout, or one over other metadata units than its storage's, admits none.
//!
//! Each history runs on two tenures. The cold one is a first tenure whose attach bound a layout of three
//! four-unit slots and that wrote its first checkpoint into slot 0 under it; its cases run on that tenure's own
//! volume. The warm one is the successor that loads that checkpoint. Slot `k` holds prefix units `9 + 4k` to
//! `12 + 4k`, and the delta region starts at unit 21. A layout of three two-unit slots over the same metadata
//! units maps unit 0 of its slot 1 to prefix unit 11, a unit of the named slot 0, and starts its delta region at
//! unit 15, a unit of slot 1.
//!
//! Each case checks which commands the device accepted inside the metadata prefix and reads the prefix's bytes.
//! Its control runs the same steps under the bound layout.

use super::super::sim_tests::{prefix, storage};
use super::super::tests::{live, tick};
use super::entry_cap::{
    BOUNDS, ENTRIES, First, Published, first_publish, first_tenure, layout, records_naming,
};
use crate::failover::records::{Layout, NamedCheckpoint, ShardRecord, Suffix, UNIT_ENTRIES};
use crate::failover::restart::tests as restart_tests;
use crate::storage::checkpoint::tests::{open_loaded, open_suffix_under_refused_bounds};
use crate::storage::checkpoint::{Checkpoint, PossiblyNamed, StagedCheckpoint, WriteRefused};
use crate::storage::device::sim::{Capture, Media, media};
use crate::storage::device::{BufferArena, Operation};
use crate::storage::ledger::EngineBudget;
use crate::storage::record::Crc32c;
use crate::storage::recovery::capture_tests::entry;
use crate::storage::recovery::delta::{Record, blocks};
use crate::storage::recovery::{session_at, session_over};
use crate::storage::store::Key as StoreKey;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume::bootstrap_tests::{positions, submitted_in};
use crate::storage::volume::checkpoint::{UnitDone, UnitRefused};
use crate::storage::volume_fixture::{Device, MEDIA, arena_with, attach_under, bootstrap, fenced};
use crate::storage::{IO_UNIT, LoadedEnds, MetadataOutcome, ServingAuthority, Storage, WarmSource};

#[path = "floor_journal_tests.rs"]
mod floor_journal;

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

/// The warm successor on `medium` bumps `E` and attaches `storage`'s volume over a warm source of the record that
/// bump committed and [`layout`]. `attached` returns the device as the attach left it, before its first poll, and
/// the checkpoint the shard record names.
fn attached<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
    (records, medium): (&Shared, &Media),
) -> (Device<'s, 'a>, NamedCheckpoint) {
    let mut host = client(records);
    let read = host
        .read::<ShardRecord>(StoreKey::Shard(shard()))
        .expect("premise: the shard record reads");
    let bumped = host
        .bump(&read)
        .expect("premise: the successor's bump of E");
    let record = *bumped.committed().value();
    let mut authority =
        ServingAuthority::fixture_under(session_over(restart_tests::shard_record(4)));
    authority.warm =
        WarmSource::new(&record, layout(), authority.session(), &fenced(&[])).map(Box::new);
    assert!(
        authority.warm.is_some(),
        "premise: the record mints a warm source"
    );
    let (volume, control) =
        attach_under(storage, buffers, medium, authority).expect("premise: the warm attach");
    let named = (record.checkpoint).expect("premise: the record names a checkpoint");
    assert_eq!(named.slot, 0, "premise: the record names slot 0");
    (Device { volume, control }, named)
}

/// [`attached`], whose volume loads to `Open` and reaches `Live`.
fn successor<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
    (records, medium): (&Shared, &Media),
) -> (Device<'s, 'a>, NamedCheckpoint) {
    let (
        Device {
            mut volume,
            control,
        },
        named,
    ) = attached(storage, buffers, (records, medium));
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
    (Device { volume, control }, named)
}

/// The tenure a history runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attach {
    /// The first tenure, attached cold under an authority that carries [`layout`], after its first Publish.
    Cold,
    /// The successor, attached over a warm source of the first tenure's checkpoint and loaded.
    Warm,
}

const ATTACHES: [Attach; 2] = [Attach::Cold, Attach::Warm];

/// A tenure's volume, live, with the checkpoint its shard record names in slot 0, the store that holds the record
/// and the media.
struct History<'s, 'a> {
    dev: Device<'s, 'a>,
    named: NamedCheckpoint,
    records: Shared,
    medium: Media,
}

/// The history of `attach` on `storage`: three keys filled and captured into slot 0 under the four-unit layout by
/// the first tenure, whose volume the cold history returns, and loaded by the successor, whose volume the warm
/// history returns.
fn history<'s, 'a>(
    attach: Attach,
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
) -> History<'s, 'a> {
    four_unit_layout();
    match attach {
        Attach::Cold => {
            let medium = media(MEDIA);
            let Published {
                dev,
                records,
                committed,
                ..
            } = first_publish(storage, buffers, &medium, (3, First::default()));
            let named = (committed.value().checkpoint).expect("premise: the Publish named a slot");
            assert_eq!(named.slot, 0, "premise: the record names slot 0");
            History {
                dev,
                named,
                records,
                medium,
            }
        }
        Attach::Warm => {
            let (records, medium, _) = first_tenure(3, First::default());
            let (dev, named) = successor(storage, buffers, (&records, &medium));
            History {
                dev,
                named,
                records,
                medium,
            }
        }
    }
}

fn prefix_units(capture: &Capture, operation: Operation) -> Vec<u64> {
    assert!(
        !capture.overflow,
        "premise: the capture holds every device event"
    );
    let unit = IO_UNIT as u64;
    submitted_in(capture, operation)
        .filter_map(|(_, start)| (start < prefix() * unit).then_some(start / unit))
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

/// Stages the write of unit 0 of a stage that reserves slot 1 under `over`, or with `read_back` the read-back of
/// that unit, on `dev`, whose record names `named` in slot 0, and runs the device until the command ends.
fn unit_command_on(
    dev: &mut Device<'_, '_>,
    (named, medium): (NamedCheckpoint, &Media),
    over: Layout,
    read_back: bool,
) -> Staged {
    let loaded = four_unit_layout();
    let pair = dev.pair();
    let slot_zero = 9..loaded
        .prefix_unit(1, 0)
        .expect("premise: the layout holds slot 1");
    let before = prefix_bytes(medium, slot_zero.clone());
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
    let capture = dev.control.capture();
    let accepted = (
        prefix_units(&capture, Operation::Write),
        prefix_units(&capture, Operation::Read),
    );
    stage.abandon(&mut possible);
    Staged {
        staged,
        ended,
        accepted,
        named_kept: prefix_bytes(medium, slot_zero) == before,
        marked_written: !possible.quarantined().is_empty(),
    }
}

/// [`unit_command_on`] the volume of `attach`'s history.
fn unit_command(attach: Attach, over: Layout, read_back: bool) -> Staged {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let History {
        mut dev,
        named,
        medium,
        ..
    } = history(attach, &storage, &buffers);
    unit_command_on(&mut dev, (named, &medium), over, read_back)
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

/// A unit's address comes from its set's layout, so the volume stages a unit write only under the layout its
/// attach bound, on the cold tenure that published under it and on the warm successor that loaded under it.
#[test]
fn a_set_under_another_layout_than_the_attach_bound_stages_no_unit_write() {
    let (loaded, narrow) = layouts();
    for attach in ATTACHES {
        assert_eq!(
            unit_command(attach, narrow, false),
            Staged {
                staged: Err(UnitRefused::Layout),
                ended: None,
                accepted: (Vec::new(), Vec::new()),
                named_kept: true,
                marked_written: false,
            },
            "{attach:?}: the write of a unit the two-unit layout places at prefix unit 11, in the named slot"
        );
        assert_eq!(
            unit_command(attach, loaded, false),
            Staged {
                staged: Ok(()),
                ended: Some(UnitDone::Written {
                    slot: 1,
                    unit: 0,
                    count: 1
                }),
                accepted: (vec![13], Vec::new()),
                named_kept: true,
                marked_written: true,
            },
            "{attach:?}: the control, the same write under the bound layout, lands in slot 1"
        );
    }
}

/// A read-back verifies the bytes at the address its set's layout gives, so the volume stages it only under the
/// layout its attach bound.
#[test]
fn a_set_under_another_layout_than_the_attach_bound_stages_no_read_back() {
    let (loaded, narrow) = layouts();
    for attach in ATTACHES {
        assert_eq!(
            unit_command(attach, narrow, true),
            Staged {
                staged: Err(UnitRefused::Layout),
                ended: None,
                accepted: (Vec::new(), Vec::new()),
                named_kept: true,
                marked_written: false,
            },
            "{attach:?}: the read-back of a unit the two-unit layout places at prefix unit 11, in the named slot"
        );
        assert_eq!(
            unit_command(attach, loaded, true),
            Staged {
                staged: Ok(()),
                ended: Some(UnitDone::Read {
                    slot: 1,
                    unit: 0,
                    count: 1
                }),
                accepted: (Vec::new(), vec![13]),
                named_kept: true,
                marked_written: false,
            },
            "{attach:?}: the control, the same read-back under the bound layout, reads slot 1"
        );
    }
}

/// What the delta writer did with the one sealed block of a log.
#[derive(Debug, PartialEq, Eq)]
struct Drained {
    outcome: MetadataOutcome,
    /// The unit that each write of the device began in, inside the prefix and past it, after the block sealed.
    written: Vec<u64>,
    /// Whether each of those writes ended ahead of the next one's submission.
    in_turn: bool,
    /// Whether the block still waits for its write.
    pending: bool,
    /// Whether the three checkpoint slots of the bound layout hold the bytes they held when the block sealed.
    slots_kept: bool,
    /// Whether the log's durable prefix and the volume's published prefix word read as when the block sealed.
    prefix_kept: bool,
}

/// Opens `storage`'s log by hand over `over` at LSN `start` under the pair of `dev`, its attached volume, so the
/// pair check passes and the layout alone decides the block's write, seals one block and runs the device. With
/// `closed`, the log's admission closes once its block sealed and before the first tick, so the delta writer first
/// reads the log closed.
fn drained_on(
    storage: &Storage<TestPlatform>,
    (dev, medium): (&mut Device<'_, '_>, &Media),
    over: Layout,
    (start, closed): (u64, bool),
) -> Drained {
    let loaded = four_unit_layout();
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
        if closed {
            log.close();
        }
        opened && recorded && log.pending() && log.is_open() != closed
    });
    assert_eq!(
        sealed,
        Ok(true),
        "premise: the log opened and holds one sealed block, with its admission closed where the case closes it"
    );
    let slots = 9..loaded.units - blocks(&loaded);
    let before = prefix_bytes(medium, slots.clone());
    let prefix = |dev: &Device<'_, '_>| {
        let word = (dev.volume.journal_words.prefix).load(std::sync::atomic::Ordering::Acquire);
        (storage.with_suffix(|log| log.durable()), word)
    };
    let durable = prefix(dev);
    dev.control.clear_capture();
    for _ in 0..TICKS {
        tick(&mut dev.volume, &dev.control);
    }
    let capture = dev.control.capture();
    assert!(!capture.overflow, "premise: the capture holds every event");
    let (tokens, starts): (Vec<_>, Vec<_>) = submitted_in(&capture, Operation::Write).unzip();
    let spans: Vec<_> = (tokens.into_iter())
        .map(|token| positions(&dev.control, token))
        .collect();
    let in_turn = (spans.windows(2)).all(|pair| pair[0].1.is_some_and(|ended| ended < pair[1].0));
    Drained {
        outcome: dev.volume.metadata_outcome(),
        written: starts.iter().map(|start| start / IO_UNIT as u64).collect(),
        in_turn,
        pending: storage.with_suffix(|log| log.pending()) == Ok(true),
        slots_kept: prefix_bytes(medium, slots) == before,
        prefix_kept: prefix(dev) == durable,
    }
}

/// [`drained_on`] the volume of `attach`'s history.
fn drained(attach: Attach, over: Layout, start: u64, closed: bool) -> Drained {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let History {
        mut dev, medium, ..
    } = history(attach, &storage, &buffers);
    drained_on(&storage, (&mut dev, &medium), over, (start, closed))
}

/// A log maps each block to a prefix unit by the layout it opened over, so the delta writer writes a block only
/// of a log opened over the layout the attach bound, on the cold tenure and on the warm successor. A close keeps
/// the log's layout with its sealed blocks, so the same holds for a log whose admission closed before its block
/// drained. The warm successor's arena holds four maintenance buffers, so it owes its root, slot A's unit 0. Under
/// another layout the device sees no write at all, that root's among them. Under the bound one the root's write has ended
/// ahead of the block's submission.
#[test]
fn a_log_opened_over_another_layout_than_the_attach_bound_has_no_block_written() {
    let loaded = four_unit_layout();
    let narrow = two_unit_layout(loaded);
    let first = |layout: &Layout| layout.units - blocks(layout);
    // LSN `blocks(&narrow)` wraps to offset 0 in the two-unit layout's delta region.
    let start = blocks(&narrow);
    assert_eq!(
        (first(&narrow), loaded.prefix_unit(1, 0), first(&loaded)),
        (15, Some(13), 21),
        "premise: the two-unit layout's delta region starts inside the bound layout's slot 1, units 13 to 16"
    );
    for (attach, closed) in ATTACHES.into_iter().flat_map(|a| [(a, false), (a, true)]) {
        let (buffers, root) = match attach {
            Attach::Cold => (1, None),
            Attach::Warm => (4, Some(0)),
        };
        crate::storage::volume_fixture::MAINTENANCE_COUNT.set(buffers);
        let block = first(&loaded) + start % blocks(&loaded);
        assert_eq!(
            drained(attach, narrow, start, closed),
            Drained {
                outcome: MetadataOutcome::MetadataFailed,
                written: Vec::new(),
                in_turn: true,
                pending: true,
                slots_kept: true,
                prefix_kept: true,
            },
            "{attach:?}, closed {closed}: the block of a log over the two-unit layout, which that layout places at prefix unit 15"
        );
        assert_eq!(
            drained(attach, loaded, start, closed),
            Drained {
                outcome: MetadataOutcome::Open,
                written: root.into_iter().chain([block]).collect(),
                in_turn: true,
                pending: false,
                slots_kept: true,
                prefix_kept: false,
            },
            "{attach:?}, closed {closed}: the control, the same block of a log over the bound layout, lands in its delta region, behind the root that the tenure owes"
        );
    }
}

/// What an opening of the suffix under a set left.
#[derive(Debug, PartialEq, Eq)]
struct Opening {
    opened: Result<bool, WriteRefused>,
    /// Whether the shard record's version or its request count moved.
    requested: bool,
    /// Whether the log's admission is open.
    open: bool,
    /// Whether the log left the place of a log that never opened: session 0 at LSN 0.
    placed: bool,
    /// Whether the capture mutex's own guard reads the log, its packer included, as it read ahead of the opening.
    kept: bool,
}

/// Opens the suffix of `dev`'s tenure on `storage` under a set of that tenure over `over`, whose record in
/// `records` names `named`. The checkpoint's slot and unit count fit the two-unit and the four-unit layout, so
/// neither coordinate decides.
fn opening_on(
    storage: &Storage<TestPlatform>,
    dev: &mut Device<'_, '_>,
    (records, named): (&Shared, NamedCheckpoint),
    over: Layout,
) -> Opening {
    assert!(
        named.slot < 3 && (1..=2).contains(&named.units),
        "premise: the checkpoint's slot and unit count fit both layouts: {named:?}"
    );
    let mut host = client(records);
    let current = host
        .read::<ShardRecord>(StoreKey::Shard(shard()))
        .expect("premise: the shard record reads");
    assert_eq!(current.value().checkpoint, Some(named), "premise");
    let own = crate::failover::retire::Target::of(current.value());
    let ends = (dev.volume.certified())
        .unwrap_or_else(|| LoadedEnds::assumed(dev.pair(), current.value().active, &[]));
    let state = || {
        let store = records.0.borrow();
        let key = StoreKey::Shard(shard());
        (store.current(&key).unwrap().version, store.requests(&key))
    };
    let before = state();
    let whole = || {
        let capture = (storage.pool().capture_lock()).expect("premise: the capture mutex is free");
        let log = &capture.suffix;
        let read = (log.is_open(), log.recorded());
        (read, log.block_write(), format!("{log:?}"))
    };
    let found = whole();
    let mut possible = PossiblyNamed::new(dev.pair(), over, Some(named));
    let opened = open_loaded(
        &mut host,
        &mut possible,
        (current, own),
        (storage, &ends),
        BOUNDS,
    )
    .0;
    let left = whole();
    let unplaced = Suffix {
        session: 0,
        start: 0,
        certified: 0,
        end: 0,
    };
    Opening {
        opened: opened.map(|(_, opened)| opened),
        requested: state() != before,
        open: left.0.0,
        placed: left.0.1 != unplaced,
        kept: left == found,
    }
}

/// [`opening_on`] the volume of `attach`'s history.
fn opening(attach: Attach, over: Layout) -> Opening {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let History {
        mut dev,
        named,
        records,
        ..
    } = history(attach, &storage, &buffers);
    opening_on(&storage, &mut dev, (&records, named), over)
}

/// The log maps each block by the set's layout, so the suffix opens only under the layout the attach bound. An
/// opening under the two-unit layout, whose delta region starts six units below the bound layout's, is refused
/// before any store request and leaves the log unplaced, on the cold tenure and on the warm successor.
#[test]
fn an_opening_under_another_layout_than_the_attach_bound_sends_no_request_and_places_no_log() {
    let (loaded, narrow) = layouts();
    for attach in ATTACHES {
        assert_eq!(
            opening(attach, narrow),
            Opening {
                opened: Err(WriteRefused::Layout),
                requested: false,
                open: false,
                placed: false,
                kept: true,
            },
            "{attach:?}: the opening under the two-unit layout"
        );
        assert_eq!(
            opening(attach, loaded),
            Opening {
                opened: Ok(true),
                requested: true,
                open: true,
                placed: true,
                kept: false,
            },
            "{attach:?}: the control, the same opening under the bound layout"
        );
    }
}

/// Whether `storage` and its attached volume `dev` admit `layout`; the two read one rule over the same words.
fn admitted(storage: &Storage<TestPlatform>, dev: &Device<'_, '_>, layout: &Layout) -> bool {
    let (by_storage, by_volume) = (
        storage.admits_layout(layout),
        dev.volume.admits_layout(layout),
    );
    assert_eq!(by_storage, by_volume, "{layout:?}");
    by_volume
}

/// The attach stores the layout it binds ahead of its block-write verdict. From the attach's return, before the
/// volume's first poll, the storage and the volume admit the bound layout and refuse a valid layout of another
/// shape over the same metadata units, after a cold attach whose authority carries the layout and after a warm
/// attach whose source reads under it. An opening under the other layout on the warm storage is refused with no
/// store request and the log unplaced.
#[test]
fn an_attach_admits_the_layout_it_bound_alone_before_its_first_poll() {
    let (loaded, narrow) = layouts();
    assert!(
        narrow.units == loaded.units,
        "premise: the same metadata units"
    );
    let cold_storage = storage(1);
    let buffers = arena_with(4, 9);
    let authority = ServingAuthority::fixture_under(session_over(restart_tests::shard_record(3)))
        .laid_out(loaded);
    assert!(
        authority.warm.is_none(),
        "premise: the authority carries no warm source"
    );
    let (volume, control) = attach_under(&cold_storage, &buffers, &media(MEDIA), authority)
        .expect("premise: the cold attach");
    let cold = Device { volume, control };
    let (records, medium, _) = first_tenure(3, First::default());
    let warm_storage = storage(1);
    let warm_buffers = arena_with(4, 9);
    let (mut warm, named) = attached(&warm_storage, &warm_buffers, (&records, &medium));
    for (kind, storage, dev) in [
        ("cold", &cold_storage, &cold),
        ("warm", &warm_storage, &warm),
    ] {
        assert!(
            dev.volume.readiness().initializing(),
            "{kind}: premise: no poll ran"
        );
        assert!(
            storage.block_write().is_some(),
            "{kind}: premise: the attach stored its verdict"
        );
        assert!(admitted(storage, dev, &loaded), "{kind}: the bound layout");
        assert!(
            !admitted(storage, dev, &narrow),
            "{kind}: another shape over the same metadata units"
        );
    }
    assert_eq!(
        opening_on(&warm_storage, &mut warm, (&records, named), narrow),
        Opening {
            opened: Err(WriteRefused::Layout),
            requested: false,
            open: false,
            placed: false,
            kept: true,
        },
        "the opening under the other layout before the warm volume's first poll"
    );
}

/// The attach binds the volume record's layout as its authority carries it, and the volume admits it only where
/// it spans the storage's metadata units. After a cold attach under a layout of one more metadata unit than the
/// storage's, the volume admits neither that layout nor the layout over its own units, so it stages no unit under
/// either.
#[test]
fn a_cold_attach_under_a_layout_over_other_units_than_the_storages_admits_none() {
    let (loaded, _) = layouts();
    let wider = Layout {
        units: loaded.units + 1,
        ..loaded
    };
    assert_eq!(wider.check_floor(), Ok(()), "premise: a valid layout");
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let medium = media(MEDIA);
    let authority = ServingAuthority::fixture_under(session_over(restart_tests::shard_record(3)))
        .laid_out(wider);
    let (mut volume, control) =
        attach_under(&storage, &buffers, &medium, authority).expect("premise: the cold attach");
    bootstrap(&mut volume, &control);
    let mut dev = Device { volume, control };
    assert!(!admitted(&storage, &dev, &wider), "the carried layout");
    assert!(
        !admitted(&storage, &dev, &loaded),
        "the layout over the storage's own metadata units"
    );
    let named = NamedCheckpoint {
        slot: 0,
        session: dev.pair().1,
        capture: 1,
        units: 2,
    };
    for over in [wider, loaded] {
        for read_back in [false, true] {
            let staged = unit_command_on(&mut dev, (named, &medium), over, read_back);
            assert_eq!(
                (staged.staged, staged.ended, staged.accepted),
                (Err(UnitRefused::Layout), None, (Vec::new(), Vec::new())),
                "{over:?}, read-back {read_back}"
            );
        }
    }
}

/// A volume whose attach carried no layout admits no checkpoint unit and no suffix work: a set over the layout of
/// the storage's own metadata units stages no unit write and no read-back, an opening under it is refused with
/// no store request and the log unplaced, and a log opened by hand over it has no block written. The cold arms
/// of the cases above are the controls: the same steps on a volume whose attach bound that layout.
#[test]
fn a_cold_attach_that_carried_no_layout_stages_no_unit_opens_no_suffix_and_drains_no_block() {
    let (loaded, _) = layouts();
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let medium = media(MEDIA);
    let authority = ServingAuthority::fixture_under(session_over(restart_tests::shard_record(3)));
    assert!(
        authority.bound_layout().is_none(),
        "premise: the authority carries no layout"
    );
    let (mut volume, control) =
        attach_under(&storage, &buffers, &medium, authority).expect("premise: the cold attach");
    bootstrap(&mut volume, &control);
    let mut dev = Device { volume, control };
    assert!(
        !admitted(&storage, &dev, &loaded),
        "the layout over the storage's own metadata units"
    );
    let named = NamedCheckpoint {
        slot: 0,
        session: dev.pair().1,
        capture: 1,
        units: 2,
    };
    for read_back in [false, true] {
        let staged = unit_command_on(&mut dev, (named, &medium), loaded, read_back);
        assert_eq!(
            (staged.staged, staged.ended, staged.accepted),
            (Err(UnitRefused::Layout), None, (Vec::new(), Vec::new())),
            "read-back {read_back}"
        );
    }
    let records = records_naming(Some(named));
    assert_eq!(
        opening_on(&storage, &mut dev, (&records, named), loaded),
        Opening {
            opened: Err(WriteRefused::Layout),
            requested: false,
            open: false,
            placed: false,
            kept: true,
        },
        "the opening"
    );
    let start = blocks(&loaded);
    assert_eq!(
        drained_on(&storage, (&mut dev, &medium), loaded, (start, false)),
        Drained {
            outcome: MetadataOutcome::MetadataFailed,
            written: Vec::new(),
            in_turn: true,
            pending: true,
            slots_kept: true,
            prefix_kept: true,
        },
        "the block of a log opened by hand"
    );
}

/// A takeover carries its volume record's layout to the attach where the shard record names no checkpoint, so
/// the tenure that attaches cold is bound as a warm one is. The takeover runs over a store whose volume record
/// holds the four-unit layout; the authority built from it carries no warm source, and from its attach's return
/// the volume admits that layout and refuses the two-unit layout over the same metadata units.
#[test]
fn a_takeover_over_a_record_that_names_no_checkpoint_binds_its_volume_records_layout_at_the_cold_attach()
 {
    use crate::failover::takeover::tests::{
        Card, a_holds_c_registered, c_host, c_pair, fence_owner, stored_c, takeover_of,
    };
    use crate::storage::volume::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
    use crate::storage::volume::warm::sim_tests::attach_successor;
    let (loaded, narrow) = layouts();
    let records = records_naming(None);
    fence_owner(&records);
    let taken = takeover_of(&records, c_host())
        .run(
            &mut client(&records),
            &stored_c(),
            &mut Card::new(c_pair(), &a_holds_c_registered()),
        )
        .expect("premise: the takeover reaches its admission capability");
    assert!(
        taken.warm().is_none(),
        "premise: the record names no checkpoint"
    );
    assert_eq!(taken.layout(), loaded, "the capability carries the layout");
    let own = taken.fenced().own();
    let (authority, _fencing) =
        ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);
    assert_eq!(authority.bound_layout(), Some(loaded));
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (volume, _control, _registry) =
        attach_successor(&storage, &buffers, &media(MEDIA), authority, own);
    for (layout, admits) in [(loaded, true), (narrow, false)] {
        assert_eq!(storage.admits_layout(&layout), admits, "{layout:?}");
        assert_eq!(volume.admits_layout(&layout), admits, "{layout:?}");
    }
}

/// A store step's inputs: the layout the storage's words bound, the layout of the step's set, and the layout the
/// tenure's log opened over, `None` for a log that never opened.
type StepRow = (&'static str, Option<Layout>, Layout, Option<Layout>);

#[test]
fn a_store_step_under_another_layout_than_the_attach_bound_sends_no_request_and_leaves_the_log() {
    use super::{Cause, Own, Record, key, named, restart_tests, take};
    use crate::failover::records::Ancestry;
    use crate::storage::checkpoint::tests::suffix_step_under_refused_bounds;
    use crate::storage::checkpoint::{SuffixBounds, SuffixDue};
    use crate::storage::device::BlockWrite;
    use crate::storage::recovery::delta::Identity;
    use crate::storage::volume::warm::sim_tests::{SUFFIX_LIMITS, predecessor_session};
    let (bound, other) = layouts();
    let (region, wider) = (blocks(&bound), blocks(&other));
    assert!(
        region < wider,
        "premise: the other layout's delta region holds more blocks"
    );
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
        step: wider,
        margin: 8,
    };
    let rows: [StepRow; 7] = [
        ("the control", Some(bound), bound, Some(bound)),
        ("a set of another layout", Some(bound), other, Some(bound)),
        (
            "a log opened over another layout",
            Some(bound),
            bound,
            Some(other),
        ),
        (
            "a set and a log that agree, under another attach",
            Some(bound),
            other,
            Some(other),
        ),
        ("an attach that bound no layout", None, bound, Some(bound)),
        (
            "the control over a log that never opened",
            Some(bound),
            bound,
            None,
        ),
        (
            "a set of another layout over a log that never opened",
            Some(bound),
            other,
            None,
        ),
    ];
    let record = StoreKey::Shard(shard());
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for (name, attached, set, logged) in rows {
            let arm = format!("{write:?}, {name}");
            let refused = attached != Some(set) || logged.is_some_and(|logged| logged != set);
            let storage = storage(1);
            storage.set_attached_pair(tenure).unwrap();
            if let Some(attached) = attached {
                storage.set_attached_layout(attached).unwrap();
            }
            storage.set_block_write(write).unwrap();
            let records = restart_tests::store(
                ShardRecord {
                    checkpoint: Some(named()),
                    cut: 4,
                    ancestry: Ancestry::new(&[mine]).unwrap(),
                    ..restart_tests::shard_record(4)
                },
                restart_tests::volume_record(),
            );
            if let Some(logged) = logged {
                let remove = Record::Remove {
                    identity: Identity {
                        key: key(1),
                        allocation: 1,
                        session,
                        version: 1,
                    },
                    cause: Cause::Evict,
                };
                let durable = storage.with_suffix(|log| {
                    let identity = (Crc32c::detect(), shard());
                    assert!(log.open(identity, (SUFFIX_LIMITS, &logged), mine, 0));
                    log.inherits(true);
                    log.append(1, &remove).unwrap();
                    log.seal_cut();
                    let (lsn, _) = take(log).unwrap();
                    log.written(lsn);
                    log.durable()
                });
                assert_eq!(durable, Ok(mine.certified + 1), "{arm}: premise");
            }
            // The capture mutex's own guard reads the log with no change of an unused log's packer.
            let whole = || format!("{:?}", storage.pool().capture_lock().unwrap().suffix);
            let packer = || storage.pool().capture_lock().unwrap().suffix.block_write();
            let mut host = client(&records);
            let stored = |host: &mut _| {
                let read =
                    crate::storage::store::Client::read::<ShardRecord>(host, record).unwrap();
                (read.version(), *read.value())
            };
            let mut possible = PossiblyNamed::new(tenure, set, Some(named()));
            let read = host.read::<ShardRecord>(record).unwrap();
            let own = Own::of(read.value());
            let requests = || records.0.borrow().requests(&record);
            let before = (whole(), packer(), stored(&mut host), requests());
            let (stepped, due) = suffix_step_under_refused_bounds(
                &mut host,
                &mut possible,
                (read.clone(), own),
                &storage,
                bounds,
            );
            let stepped =
                stepped.map(|read| (read.version(), read.value().ancestry.as_slice().to_vec()));
            let sent = requests() - before.3;
            if refused {
                assert_eq!(stepped, Err(WriteRefused::Layout), "{arm}");
                assert_eq!(due, None, "{arm}: a refused step returns no signal");
                assert_eq!(sent, 0, "{arm}: no request for the shard record");
                assert_eq!(
                    (whole(), packer(), stored(&mut host)),
                    (before.0, before.1, before.2),
                    "{arm}: the log, its packer and the stored record stay"
                );
                continue;
            }
            let Some(_) = logged else {
                assert_eq!(
                    (stepped, due, sent, packer()),
                    (
                        Ok((read.version(), vec![mine])),
                        Some(SuffixDue::default()),
                        0,
                        write
                    ),
                    "{arm}: the step samples the unused log, sets its packer and writes nothing"
                );
                continue;
            };
            let extended = Suffix {
                certified: mine.certified + 1,
                end: mine.start + region,
                ..mine
            };
            assert_eq!(
                stepped.map(|(_, chain)| chain),
                Ok(vec![extended]),
                "{arm}: the step certifies the durable block and extends to the bound region's last block"
            );
            assert_eq!(
                (due.is_some(), sent),
                (true, 1),
                "{arm}: the signals and the one request for both ends"
            );
            assert_eq!(stored(&mut host).1.ancestry.as_slice(), [extended], "{arm}");
        }
    }
}

/// `suffix_step` judges the layout the hook publishes for `tenure` before the capture mutex attempt. For `bound`, the step samples the unused log, applies the published `BlockWrite` to its packer, and returns the clear signal while preserving the store request count. For `other` or an unbound layout, the step returns `Layout` and preserves the log. In the control row, the step returns the original read and `None` for the signals.
#[test]
fn a_store_step_that_an_attach_publishes_inside_judges_the_layout_that_attach_bound() {
    use super::{Own, named, restart_tests};
    use crate::failover::records::Ancestry;
    use crate::storage::capture::AHEAD_OF_SUFFIX_LOCK;
    use crate::storage::checkpoint::{SuffixBounds, SuffixDue, suffix_step};
    use crate::storage::device::BlockWrite;
    use crate::storage::recovery::JournalWords;
    use crate::storage::volume::warm::sim_tests::{SUFFIX_LIMITS, predecessor_session};
    let (bound, other) = layouts();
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
        step: blocks(&bound),
        margin: 8,
    };
    let record = StoreKey::Shard(shard());
    let rows: [(&str, Option<Option<Layout>>); 4] = [
        ("the attach binds the set's layout", Some(Some(bound))),
        ("the attach binds another layout", Some(Some(other))),
        ("the attach binds no layout", Some(None)),
        ("no attach publishes", None),
    ];
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for (name, published) in rows {
            let arm = format!("{write:?}, {name}");
            let storage = storage(1);
            let records = restart_tests::store(
                ShardRecord {
                    checkpoint: Some(named()),
                    cut: 4,
                    ancestry: Ancestry::new(&[mine]).unwrap(),
                    ..restart_tests::shard_record(4)
                },
                restart_tests::volume_record(),
            );
            let mut host = client(&records);
            let mut possible = PossiblyNamed::new(tenure, bound, Some(named()));
            let read = host.read::<ShardRecord>(record).unwrap();
            let own = Own::of(read.value());
            let words = storage.pool().journal_words();
            assert_eq!(
                (words.attachment(), storage.admits_layout(&bound)),
                (None, false),
                "{arm}: premise: the words hold no verdict when the step starts"
            );
            // Inspecting `suffix` through the capture guard preserves the unused log's packer.
            let whole = || format!("{:?}", storage.pool().capture_lock().unwrap().suffix);
            let packer = || storage.pool().capture_lock().unwrap().suffix.block_write();
            let requests = || records.0.borrow().requests(&record);
            let before = (whole(), packer(), requests());
            if let Some(layout) = published {
                let publish = move |words: &JournalWords| {
                    let publication = words.claim().expect("the words' first claim");
                    publication.publish(tenure, layout, write);
                };
                AHEAD_OF_SUFFIX_LOCK.with(|ahead| *ahead.borrow_mut() = Some(Box::new(publish)));
            }
            let (stepped, due) = suffix_step(
                &mut host,
                &mut possible,
                (read.clone(), own),
                &storage,
                bounds,
                &mut Default::default(),
            );
            assert!(
                AHEAD_OF_SUFFIX_LOCK.with(|ahead| ahead.borrow().is_none()),
                "{arm}: the step ran the publication ahead of its try of the mutex"
            );
            assert_eq!(
                (words.attachment(), storage.admits_layout(&bound)),
                (
                    published.map(|_| (write, Some(tenure))),
                    published == Some(Some(bound))
                ),
                "{arm}: the words behind the step"
            );
            let stepped =
                stepped.map(|read| (read.version(), read.value().ancestry.as_slice().to_vec()));
            let unchanged = Ok((read.version(), vec![mine]));
            assert_eq!(requests() - before.2, 0, "{arm}: no store request");
            match published {
                Some(Some(layout)) if layout == bound => assert_eq!(
                    (stepped, due, packer()),
                    (unchanged, Some(SuffixDue::default()), write),
                    "{arm}: the step samples the unused log under the layout the attach bound"
                ),
                Some(_) => assert_eq!(
                    (stepped, due, whole(), packer()),
                    (Err(WriteRefused::Layout), None, before.0, before.1),
                    "{arm}: the step refuses the layout and leaves the log and its packer"
                ),
                None => assert_eq!(
                    (stepped, due, whole(), packer()),
                    (unchanged, None, before.0, before.1),
                    "{arm}: a step on a storage with no verdict samples nothing"
                ),
            }
        }
    }
}

#[test]
fn an_opening_refused_for_its_layout_leaves_an_unused_logs_packer_as_the_guard_read_it() {
    use super::{Own, named, restart_tests};
    use crate::failover::records::Ancestry;
    use crate::storage::checkpoint::SuffixBounds;
    use crate::storage::device::BlockWrite;
    use crate::storage::volume::warm::sim_tests::{SUFFIX_LIMITS, predecessor_session};
    let (bound, other) = layouts();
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
        step: 2,
        margin: 1,
    };
    let rows = [
        ("the control", Some(bound), bound),
        ("a set of another layout", Some(bound), other),
        ("an attach that bound no layout", None, bound),
    ];
    let record = StoreKey::Shard(shard());
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for (name, attached, set) in rows {
            let arm = format!("{write:?}, {name}");
            let storage = storage(1);
            storage.set_attached_pair(tenure).unwrap();
            if let Some(attached) = attached {
                storage.set_attached_layout(attached).unwrap();
            }
            storage.set_block_write(write).unwrap();
            let records = restart_tests::store(
                ShardRecord {
                    checkpoint: Some(named()),
                    cut: 4,
                    ancestry: Ancestry::new(&[mine]).unwrap(),
                    ..restart_tests::shard_record(4)
                },
                restart_tests::volume_record(),
            );
            // The capture mutex's own guard reads the log with no change of an unused log's packer.
            let whole = || {
                let capture = storage.pool().capture_lock().unwrap();
                let log = &capture.suffix;
                (log.block_write(), log.is_open(), format!("{log:?}"))
            };
            let mut host = client(&records);
            let mut possible = PossiblyNamed::new(tenure, set, Some(named()));
            let read = host.read::<ShardRecord>(record).unwrap();
            let own = Own::of(read.value());
            let requests = || records.0.borrow().requests(&record);
            let (before, sent) = (whole(), requests());
            assert_eq!(
                (before.0, before.1),
                (BlockWrite::Atomic, false),
                "{arm}: premise: an unused log packs under `Atomic`"
            );
            let opened = open_suffix_under_refused_bounds(
                &mut host,
                &mut possible,
                (read, own),
                (&storage, &[]),
                bounds,
            )
            .0;
            let opened = opened.map(|(_, opened)| opened);
            if attached == Some(set) {
                assert_eq!(opened, Ok(true), "{arm}: the control opens the log");
                let after = whole();
                assert_eq!(
                    (after.0, after.1),
                    (write, true),
                    "{arm}: the opened log packs under the storage's verdict"
                );
                continue;
            }
            assert_eq!(opened, Err(WriteRefused::Layout), "{arm}");
            assert_eq!(requests(), sent, "{arm}: no store request");
            assert_eq!(whole(), before, "{arm}: the log and its packer stay");
        }
    }
}

/// What a reader of the words reads behind their verdict: the verdict with the attached pair, and whether the words
/// admit each of the two layouts.
fn words_read(
    words: &crate::storage::recovery::JournalWords,
    layouts: [Layout; 2],
) -> (Option<crate::storage::recovery::Attachment>, [bool; 2]) {
    let admits = layouts.map(|layout| words.admits(&layout, layout.units));
    (words.attachment(), admits)
}

/// The attach words take one publication in their life. A second claim is refused while the first publication is in
/// flight and once it stored its verdict, and a refused claim changes no word: the pair, the layout and the verdict
/// stay the first publication's, also where the second carried another layout or none, and words published with
/// no layout stay with none.
#[test]
fn a_second_publication_of_the_attach_words_is_refused_and_changes_no_word() {
    use crate::storage::device::BlockWrite;
    use crate::storage::recovery::JournalWords;
    let first = four_unit_layout();
    let second = two_unit_layout(first);
    let pairs = [3, 4].map(|attempts| (shard(), session_at(3, attempts).get()));
    assert_ne!(pairs[0], pairs[1], "premise: two pairs");
    // A second publication as a second attach makes it: whether it claimed the words and published.
    let again = |words: &JournalWords, layout: Option<Layout>| {
        let claimed = words.claim();
        let published = claimed.is_some();
        if let Some(publication) = claimed {
            publication.publish(pairs[1], layout, BlockWrite::Sealed);
        }
        published
    };
    for bound in [Some(first), None] {
        let words = JournalWords::default();
        let publication = words.claim().expect("the words' first claim");
        assert!(
            !again(&words, Some(second)),
            "{bound:?}: a claim while the first publication is in flight"
        );
        assert_eq!(
            words_read(&words, [first, second]),
            (None, [false, false]),
            "{bound:?}: no verdict ahead of the first publication's"
        );
        publication.publish(pairs[0], bound, BlockWrite::Atomic);
        let held = (
            Some((BlockWrite::Atomic, Some(pairs[0]))),
            [bound.is_some(), false],
        );
        assert_eq!(words_read(&words, [first, second]), held, "{bound:?}");
        for layout in [Some(second), None] {
            assert!(
                !again(&words, layout),
                "{bound:?}: a claim behind the verdict, carrying {layout:?}"
            );
            assert_eq!(
                words_read(&words, [first, second]),
                held,
                "{bound:?}: a refused publication carrying {layout:?} changed a word"
            );
        }
    }
}

/// An attach whose election of the storage's bit passes, over words another publication already claimed, is
/// refused `AlreadyAttached` and leaves the pair, the layout and the verdict of that publication as they stand.
/// The control attaches the same authority over unclaimed words, which then hold its own pair and layout.
#[test]
fn an_attach_over_words_another_publication_claimed_is_refused_and_leaves_them() {
    use crate::storage::device::BlockWrite;
    use crate::storage::volume::AttachError;
    let first = four_unit_layout();
    let second = two_unit_layout(first);
    let pairs = [3, 4].map(|attempts| (shard(), session_at(3, attempts).get()));
    let buffers = arena_with(4, 9);
    for claimed in [true, false] {
        let storage = storage(1);
        let words = storage.pool().journal_words();
        if claimed {
            let publication = words.claim().expect("the words' first claim");
            publication.publish(pairs[0], Some(first), BlockWrite::Atomic);
        }
        let before = words_read(words, [first, second]);
        let authority =
            ServingAuthority::fixture_under(session_over(restart_tests::shard_record(4)))
                .laid_out(second);
        let attach = attach_under(&storage, &buffers, &media(MEDIA), authority);
        let (refusal, after) = (
            attach.as_ref().err().copied(),
            words_read(words, [first, second]),
        );
        if claimed {
            assert_eq!(refusal, Some(AttachError::AlreadyAttached));
            assert_eq!(after, before, "the refused attach changed a word");
            assert_eq!(after.0.map(|(_, pair)| pair), Some(Some(pairs[0])));
        } else {
            assert_eq!(refusal, None, "control: the attach over unclaimed words");
            assert_eq!(after.0.map(|(_, pair)| pair), Some(Some(pairs[1])));
            assert_eq!(
                after.1,
                [false, true],
                "control: the attach bound its own layout"
            );
        }
    }
}

/// The rule the volume's and the storage's `admits_layout` share, over the words an attach publishes. Before a
/// verdict the words admit no layout. A verdict with no layout bound admits none. A verdict behind a bound layout
/// admits that layout alone where it spans the storage's metadata units: a layout that differs from it in one
/// field is refused, the units, the slot count, the slot width or the entry cap, and where the bound layout spans
/// other units than the storage's the words admit none.
#[test]
fn the_attach_words_admit_the_bound_layout_equal_in_every_field_over_the_storages_units() {
    use crate::storage::device::BlockWrite;
    use crate::storage::recovery::JournalWords;
    let loaded = four_unit_layout();
    let valid = [
        Layout {
            units: loaded.units + 1,
            ..loaded
        },
        Layout {
            slots: loaded.slots + 1,
            ..loaded
        },
        Layout {
            entries: loaded.entries - 1,
            ..loaded
        },
    ];
    for other in valid {
        assert_eq!(other.check_floor(), Ok(()), "premise: {other:?} is valid");
    }
    // A slot width changes alone only as a raw input: a layout's floor ties the width to the entry cap.
    let wide = Layout {
        slot_units: loaded.slot_units + 1,
        ..loaded
    };
    let others = [valid[0], valid[1], valid[2], wide];
    let pair = (shard(), session_at(3, 3).get());
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let unbound = JournalWords::default();
        assert!(!unbound.admits(&loaded, loaded.units), "no verdict yet");
        let publication = unbound.claim().expect("the words' first claim");
        publication.publish(pair, None, write);
        for layout in [loaded, valid[0], valid[1], valid[2], wide] {
            assert!(
                !unbound.admits(&layout, layout.units),
                "{write:?}: words with no layout bound admit {layout:?}"
            );
        }
        let bound = JournalWords::default();
        bound.set_layout(loaded);
        assert!(!bound.admits(&loaded, loaded.units), "no verdict yet");
        let publication = bound.claim().expect("the words' first claim");
        publication.publish(pair, Some(loaded), write);
        assert!(bound.admits(&loaded, loaded.units), "{write:?}: bound");
        for other in others {
            assert!(
                !bound.admits(&other, loaded.units),
                "{write:?}: the words refuse {other:?}"
            );
        }
        // The same words on a storage of one more metadata unit admit neither the bound layout nor that width.
        for layout in [loaded, valid[0]] {
            assert!(
                !bound.admits(&layout, loaded.units + 1),
                "{write:?}: {layout:?} over other units than the storage's"
            );
        }
    }
}
