//! On a labeled atomic area, the bootstrap reads the root slots of the other layouts before formatting, resetting, or
//! reporting a blank device.

use super::super::super::device::sim::{Fault, Media, media};
use super::super::super::device::{DeviceStatus, Operation};
use super::super::super::record::Crc32c;
use super::super::super::recovery::{
    FormatId, Head, HeadSlots, Labeled, Layout, MetadataOutcome, Root, Slot, decode, encode,
};
use super::super::super::volume_fixture::{MEDIA, Unit, maintenance_len, root_block, root_of_unit};
use super::super::bootstrap_tests::{
    FORMAT, arena_maintaining, attach_with, over, prefix_units_at, read_starts, storage_at,
    submitted, tick, writes,
};
use super::super::metadata::{PLANT, Plant};
use super::super::sealed_sim_tests::{another_version, place_sectored, planted};
use super::super::volume_tests::storage as plain;
use super::{OTHER, below};

fn reset() -> Root {
    Root::reset(
        below(),
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    )
}

fn atomic_root(unit: u32, format: FormatId, slot: Slot) -> Vec<u8> {
    root_of_unit(unit, format, below(), slot)
}

/// For an 8,192-byte atomic unit, `ruling` places a valid `format` root at byte 4,096. That offset is slot B of the
/// sealed layout when `sealed` is true and of the 4,096-byte atomic layout otherwise. At both 8,192-byte layout slot
/// starts (0 and 8,192), `ruling` fills the eight magic bytes with `0xA5`.
fn ruling(sealed: bool, format: FormatId) -> Media {
    let store = media(MEDIA);
    match sealed {
        true => place_sectored(&store, format, &reset(), Slot::B),
        false => {
            store.borrow_mut()[4096..8192].copy_from_slice(&atomic_root(4096, format, Slot::B));
        }
    }
    store.borrow_mut()[..8].fill(0xA5);
    store.borrow_mut()[8192..8200].fill(0xA5);
    store
}

#[derive(Debug, PartialEq, Eq)]
struct Opened {
    outcome: MetadataOutcome,
    reads: Vec<u64>,
    writes: Vec<u64>,
}

fn refused(outcome: MetadataOutcome, reads: &[u64]) -> Opened {
    Opened {
        outcome,
        reads: reads.to_vec(),
        writes: Vec::new(),
    }
}

/// `fault` names a read by its device start and the fault it takes.
fn open(store: &Media, unit: u32, label: Labeled, fault: Option<(u64, Fault)>) -> Opened {
    open_refusing(store, unit, (label, None), fault, None)
}

fn open_refusing(
    store: &Media,
    unit: u32,
    (label, head): (Labeled, Option<Head>),
    fault: Option<(u64, Fault)>,
    refused: Option<u64>,
) -> Opened {
    use super::super::super::device::{RefusalReason, SubmitRefusal};
    let _unit = Unit::hold(unit);
    let arena = arena_maintaining(1, maintenance_len());
    let storage = storage_at(unit);
    let (disk, control) = over(store);
    let session = crate::storage::session_at(1, 7);
    let authority = crate::storage::ServingAuthority::fixture_under(session)
        .labeled(label)
        .headed(head);
    let mut volume = attach_with(&storage, &arena, disk, authority);
    let mut pending = fault;
    let mut refusing = refused;
    for _ in 0..256 {
        if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        if let Some(behind) = refusing
            && read_starts(&control).contains(&behind)
        {
            control.refuse_next(SubmitRefusal {
                reason: RefusalReason::InvalidRange,
                code: None,
            });
            refusing = None;
        }
        if let Some((at, planted)) = pending
            && let Some(&(token, _)) = submitted(&control, Operation::Read)
                .iter()
                .find(|(_, start)| *start == at)
        {
            control.fault(token, planted);
            pending = None;
        }
        tick(&mut volume, &control);
    }
    assert!(pending.is_none(), "the planted fault met its read");
    assert!(refusing.is_none(), "the refusal met its submit");
    let outcome = volume.metadata_outcome();
    for _ in 0..8 {
        tick(&mut volume, &control);
    }
    if outcome != MetadataOutcome::Unformatted && outcome != MetadataOutcome::Open {
        assert!(storage.is_closed(), "{label:?}: a refusal closes admission");
    }
    Opened {
        outcome,
        reads: read_starts(&control),
        writes: writes(&control),
    }
}

fn unchanged(store: &Media, opened: impl FnOnce() -> Opened) -> Opened {
    let before = store.borrow().clone();
    let opened = opened();
    assert!(
        *store.borrow() == before,
        "the medium's bytes are unchanged"
    );
    opened
}

fn the_ruling_s_image_ends_other_device() {
    for sealed in [true, false] {
        for label in [Labeled::Unlabeled, Labeled::Pending(FORMAT)] {
            let store = ruling(sealed, OTHER);
            assert_eq!(
                unchanged(&store, || open(&store, 8192, label, None)),
                refused(MetadataOutcome::OtherDevice, &[0, 8192]),
                "a verified root at byte 4,096 is another device: sealed {sealed}, {label:?}"
            );
        }
    }
}

#[test]
fn a_verified_root_at_byte_4096_behind_a_changed_unit_ends_other_device_before_any_write() {
    the_ruling_s_image_ends_other_device();
}

#[test]
#[should_panic(expected = "a verified root at byte 4,096 is another device")]
fn negative_control_an_open_that_skips_the_other_positions_formats_over_the_ruling_s_image() {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            PLANT.with(|plant| plant.set(None));
        }
    }
    let _reset = Reset;
    PLANT.with(|plant| plant.set(Some(Plant::SkipsOtherRoots)));
    the_ruling_s_image_ends_other_device();
}

#[test]
fn the_label_s_own_root_at_another_position_ends_format_mismatch() {
    for sealed in [true, false] {
        for label in [Labeled::Pending(FORMAT), Labeled::Committed(FORMAT)] {
            let store = ruling(sealed, FORMAT);
            assert_eq!(
                unchanged(&store, || open(&store, 8192, label, None)),
                refused(MetadataOutcome::FormatMismatch, &[0, 8192]),
                "sealed {sealed}, {label:?}"
            );
        }
    }
}

const ALL: [u64; 8] = [0, 4096, 8192, 12_288, 16_384, 20_480, 24_576, 28_672];

fn every_block(unit: u32) -> Vec<u64> {
    (ALL.into_iter())
        .filter(|at| at % u64::from(unit) == 0)
        .collect()
}

fn every_block_twice(unit: u32) -> Vec<u64> {
    let once = every_block(unit);
    once.iter().chain(&once).copied().collect()
}

fn scan_twice(unit: u32) -> Vec<u64> {
    let once = every_block(unit);
    once.iter().chain(once.iter().skip(2)).copied().collect()
}

#[test]
fn a_root_of_a_shorter_or_a_longer_unit_ends_other_device_at_each_unit_the_disk_presents() {
    let cases = [
        (16_384, 4096, [0, 16_384].to_vec()),
        (16_384, 8192, [0, 16_384].to_vec()),
        (4096, 16_384, every_block(4096)),
        (8192, 16_384, every_block(8192)),
        (4096, 8192, [0, 4096, 8192, 12_288].to_vec()),
        (4096, 12_288, every_block(4096)[..6].to_vec()),
        (8192, 12_288, [0, 8192, 16_384].to_vec()),
        (16_384, 12_288, [0, 16_384].to_vec()),
        (12_288, 4096, [0, 12_288].to_vec()),
        (12_288, 8192, [0, 12_288].to_vec()),
        (12_288, 16_384, every_block(12_288)),
    ];
    for (unit, old, reads) in cases {
        for (format, ended) in [
            (OTHER, MetadataOutcome::OtherDevice),
            (FORMAT, MetadataOutcome::FormatMismatch),
        ] {
            let store = planted(old as usize, &atomic_root(old, format, Slot::B));
            assert_eq!(
                unchanged(&store, || open(
                    &store,
                    unit,
                    Labeled::Pending(FORMAT),
                    None
                )),
                refused(ended, &reads),
                "unit {unit} over slot B of unit {old}"
            );
        }
        let store = planted(old as usize, &atomic_root(old, OTHER, Slot::B));
        assert_eq!(
            unchanged(&store, || open(&store, unit, Labeled::Unlabeled, None)),
            refused(MetadataOutcome::OtherDevice, &reads),
            "unit {unit} over slot B of unit {old}, no label"
        );
    }
}

#[test]
fn under_a_committed_label_another_position_s_root_ends_other_device_and_a_blank_area_blank_device()
{
    let label = Labeled::Committed(FORMAT);
    for unit in [4096, 8192, 12_288, 16_384] {
        let blank = media(MEDIA);
        assert_eq!(
            unchanged(&blank, || open(&blank, unit, label, None)),
            refused(MetadataOutcome::BlankDevice, &every_block_twice(unit)),
            "unit {unit}: a blank root area"
        );
    }
    for unit in [4096, 8192] {
        let store = planted(16_384, &atomic_root(16_384, OTHER, Slot::B));
        assert_eq!(
            unchanged(&store, || open(&store, unit, label, None)),
            refused(MetadataOutcome::OtherDevice, &every_block_twice(unit)),
            "unit {unit}: two blank slots"
        );
        for slot in [Slot::A, Slot::B] {
            let last = (slot.block() as usize + 1) * unit as usize - 1;
            store.borrow_mut()[last] = 1;
            assert_eq!(
                unchanged(&store, || open(&store, unit, label, None)),
                refused(MetadataOutcome::SlotUnreadable { slot }, &every_block(unit)),
                "unit {unit}: slot {slot:?} damaged in its last byte"
            );
            store.borrow_mut()[last] = 0;
        }
    }
    for sealed in [true, false] {
        let store = ruling(sealed, OTHER);
        assert_eq!(
            unchanged(&store, || open(&store, 8192, label, None)),
            refused(
                MetadataOutcome::SlotUnreadable { slot: Slot::A },
                &[0, 8192]
            ),
            "sealed {sealed}: both nominal slots damaged"
        );
    }
}

#[test]
fn a_whole_root_of_another_version_at_another_position_ends_with_its_own_refusal() {
    let mut block = atomic_root(4096, OTHER, Slot::B);
    another_version(&mut block);
    super::super::super::recovery::sealed_tests::reseal(&mut block);
    for label in [
        Labeled::Unlabeled,
        Labeled::Pending(FORMAT),
        Labeled::Committed(FORMAT),
    ] {
        let store = planted(4096, &block);
        let ended = MetadataOutcome::ForeignFormat {
            slot: Slot::B,
            version: 0x8003,
        };
        assert_eq!(
            unchanged(&store, || open(&store, 8192, label, None)),
            refused(ended, &[0, 8192]),
            "{label:?}"
        );
    }
}

#[test]
fn a_failed_or_short_read_of_another_position_ends_slot_unreadable_and_is_no_pass() {
    let faults = [
        Fault::Status(DeviceStatus::Kernel(-5)),
        Fault::Short { units: 0 },
    ];
    for fault in faults {
        for label in [
            Labeled::Unlabeled,
            Labeled::Pending(FORMAT),
            Labeled::Committed(FORMAT),
        ] {
            for store in [
                media(MEDIA),
                planted(16_384, &atomic_root(16_384, OTHER, Slot::B)),
            ] {
                for at in [8192, 20_480] {
                    let reads: Vec<u64> = (every_block(4096).into_iter())
                        .filter(|&start| start <= at)
                        .collect();
                    assert_eq!(
                        unchanged(&store, || open(&store, 4096, label, Some((at, fault)))),
                        refused(MetadataOutcome::SlotUnreadable { slot: Slot::B }, &reads),
                        "{label:?}, {fault:?} at byte {at}"
                    );
                }
            }
        }
    }
    for label in [
        Labeled::Unlabeled,
        Labeled::Pending(FORMAT),
        Labeled::Committed(FORMAT),
    ] {
        for store in [
            media(MEDIA),
            planted(16_384, &atomic_root(16_384, OTHER, Slot::B)),
        ] {
            assert_eq!(
                unchanged(&store, || open_refusing(
                    &store,
                    4096,
                    (label, None),
                    None,
                    Some(4096)
                )),
                refused(
                    MetadataOutcome::SlotUnreadable { slot: Slot::B },
                    &[0, 4096]
                ),
                "{label:?}: the read at byte 8,192 refused for good at its submit"
            );
        }
    }
    let mut tailed = atomic_root(16_384, OTHER, Slot::B);
    tailed[14_000] = 0xA5;
    super::super::super::recovery::sealed_tests::reseal(&mut tailed);
    let store = planted(16_384, &tailed);
    let reads = [0, 12_288, 24_576];
    for label in [
        Labeled::Unlabeled,
        Labeled::Pending(FORMAT),
        Labeled::Committed(FORMAT),
    ] {
        let whole = match label {
            Labeled::Committed(_) => MetadataOutcome::SlotUnreadable { slot: Slot::B },
            _ => MetadataOutcome::OtherDevice,
        };
        assert_eq!(
            unchanged(&store, || open(&store, 12_288, label, None)),
            refused(whole, &reads),
            "{label:?}: premise: the root verifies once its last piece is read"
        );
        let cut = Some((24_576, Fault::Short { units: 1 }));
        assert_eq!(
            unchanged(&store, || open(&store, 12_288, label, cut)),
            refused(MetadataOutcome::SlotUnreadable { slot: Slot::B }, &reads),
            "{label:?}: the read at byte 24,576 moved its first unit alone"
        );
    }
}

/// `closed_during_the_read_at` attaches over a blank device under no label, on a sealed area when `sealed` is true and
/// on a 4,096-byte atomic area otherwise. It holds the read that starts at device byte `at`, closes the volume, and
/// returns the outcome, the device starts of the reads and the answer of `Volume::format`.
fn closed_during_the_read_at(
    at: u64,
    sealed: bool,
) -> (MetadataOutcome, Vec<u64>, Result<(), MetadataOutcome>) {
    use super::super::super::device::BlockWrite;
    use super::super::super::volume_fixture::OneBlock;
    let _unit = (!sealed).then(|| Unit::hold(4096));
    let _facts = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
    let arena = arena_maintaining(1, 4096);
    let storage = plain(2);
    let store = media(MEDIA);
    let (disk, control) = over(&store);
    let session = crate::storage::session_at(1, 7);
    let authority =
        crate::storage::ServingAuthority::fixture_under(session).labeled(Labeled::Unlabeled);
    let mut volume = attach_with(&storage, &arena, disk, authority);
    let held = (0..64).find_map(|_| {
        tick(&mut volume, &control);
        let reads = submitted(&control, Operation::Read);
        reads.iter().find(|(_, start)| *start == at).copied()
    });
    let (token, _) = held.expect("the read the close meets");
    control.hold(token);
    control.set_quiesce(super::super::super::device::sim::QuiesceMode::Reset);
    for _ in 0..4 {
        let _ = volume.close();
        tick(&mut volume, &control);
    }
    assert_eq!(volume.report().metadata_failed, 1);
    assert!(storage.is_closed(), "a stopped bootstrap closes admission");
    assert!(writes(&control).is_empty());
    (
        volume.metadata_outcome(),
        read_starts(&control),
        volume.format(),
    )
}

#[test]
fn a_close_during_the_read_of_another_position_ends_the_open_with_no_write() {
    let unread = MetadataOutcome::SlotUnreadable { slot: Slot::B };
    assert_eq!(
        closed_during_the_read_at(8192, false),
        (unread, vec![0, 4096, 8192], Err(unread))
    );
}

#[test]
fn a_deadline_past_the_read_of_another_position_ends_the_open_held_with_the_outcome_bootstrapping()
{
    use crate::storage::gate_fixture::BOOTSTRAP_COMMAND_BOUND_NS as BOUND;
    const T0: u64 = 5_000_000_000;
    let _unit = Unit::hold(4096);
    let arena = arena_maintaining(1, 4096);
    let storage = plain(2);
    let store = media(MEDIA);
    let (disk, control) = over(&store);
    storage.platform.ticks(&[Some(T0)]);
    let session = crate::storage::session_at(1, 7);
    let authority =
        crate::storage::ServingAuthority::fixture_under(session).labeled(Labeled::Unlabeled);
    let mut volume = attach_with(&storage, &arena, disk, authority);
    let held = (0..64).find_map(|_| {
        tick(&mut volume, &control);
        let reads = submitted(&control, Operation::Read);
        reads.iter().find(|(_, start)| *start == 8192).copied()
    });
    let (token, _) = held.expect("premise: the scan submits the read at byte 8192");
    control.hold(token);
    tick(&mut volume, &control);
    assert!(
        crate::storage::gate_fixture::pick_drained(&volume),
        "premise: the first tick behind the scan read's submit made an empty, drained pick"
    );
    let seen = |volume: &super::super::volume_tests::TestVolume<'_, '_>| {
        (
            volume.metadata_outcome(),
            volume.readiness(),
            storage.is_closed(),
        )
    };
    storage.platform.ticks(&[Some(T0 + BOUND)]);
    for _ in 0..8 {
        tick(&mut volume, &control);
    }
    assert_eq!(
        seen(&volume),
        (
            MetadataOutcome::Bootstrapping,
            crate::storage::Readiness::Loading,
            false
        ),
        "premise: at equality with the bound the scan still loads"
    );
    storage.platform.ticks(&[Some(T0 + BOUND + 1)]);
    tick(&mut volume, &control);
    let expired = seen(&volume);
    let done = volume.report().metadata_done;
    control.release(token);
    for _ in 0..8 {
        tick(&mut volume, &control);
    }
    assert_eq!(
        (expired, seen(&volume), volume.report().metadata_done),
        (
            (
                MetadataOutcome::Bootstrapping,
                crate::storage::Readiness::Withheld,
                true
            ),
            (
                MetadataOutcome::Bootstrapping,
                crate::storage::Readiness::Withheld,
                true
            ),
            done + 1
        ),
        "past the bound the held scan read ends the open held and undecided, and its late terminal changes nothing"
    );
    assert!(writes(&control).is_empty(), "the held open writes nothing");
}

#[test]
fn a_close_during_a_nominal_probe_or_a_sealed_area_s_scan_keeps_the_outcome_bootstrapping() {
    for (at, sealed) in [(0, false), (4096, false), (8192, true)] {
        let (outcome, reads, _) = closed_during_the_read_at(at, sealed);
        assert_eq!(
            (outcome, reads.last().copied()),
            (MetadataOutcome::Bootstrapping, Some(at)),
            "the read at byte {at}, sealed {sealed}"
        );
    }
}

#[test]
fn a_position_without_its_magic_or_with_a_failed_checksum_is_no_root_and_the_device_formats() {
    let mut torn = atomic_root(4096, OTHER, Slot::B);
    torn[300] ^= 1;
    let mut unmagic = atomic_root(4096, OTHER, Slot::B);
    unmagic[0] ^= 1;
    let mut misframed = atomic_root(4096, OTHER, Slot::B);
    another_version(&mut misframed);
    misframed[12..16].copy_from_slice(&8192u32.to_le_bytes());
    super::super::super::recovery::sealed_tests::reseal(&mut misframed);
    for block in [torn, unmagic, misframed] {
        for label in [Labeled::Unlabeled, Labeled::Pending(FORMAT)] {
            let store = planted(4096, &block);
            assert_eq!(
                unchanged(&store, || open(&store, 8192, label, None)),
                refused(MetadataOutcome::Unformatted, &every_block_twice(8192)),
                "{label:?}"
            );
        }
    }
}

fn formatted(store: &Media, unit: u32, label: Labeled) -> Opened {
    use super::super::bootstrap_tests::run;
    let _unit = Unit::hold(unit);
    let arena = arena_maintaining(1, maintenance_len());
    let storage = storage_at(unit);
    let (disk, control) = over(store);
    let session = crate::storage::session_at(1, 7);
    let authority = crate::storage::ServingAuthority::fixture_under(session).labeled(label);
    let mut volume = attach_with(&storage, &arena, disk, authority);
    assert_eq!(run(&mut volume, &control), MetadataOutcome::Unformatted);
    crate::storage::store_tests::format_fixture(&mut volume).expect("formats");
    Opened {
        outcome: run(&mut volume, &control),
        reads: read_starts(&control),
        writes: writes(&control),
    }
}

fn own_roots(unit: u32) -> Media {
    let layout = Layout {
        unit,
        metadata_units: prefix_units_at(unit),
    };
    let store = media(MEDIA);
    for slot in [Slot::A, Slot::B] {
        let mut block = vec![0; unit as usize];
        encode(Crc32c::detect(), layout, FORMAT, &reset(), slot, &mut block);
        let at = slot.block() as usize * unit as usize;
        store.borrow_mut()[at..at + unit as usize].copy_from_slice(&block);
    }
    store
}

#[test]
fn the_device_s_own_roots_under_an_unchanged_layout_reset_and_a_blank_device_formats() {
    for unit in [4096, 8192, 12_288, 16_384] {
        let block = u64::from(unit);
        for label in [Labeled::Pending(FORMAT), Labeled::Committed(FORMAT)] {
            assert_eq!(
                open(&own_roots(unit), unit, label, None),
                Opened {
                    outcome: MetadataOutcome::Open,
                    reads: scan_twice(unit),
                    writes: vec![0, block],
                },
                "unit {unit}, {label:?}: the own roots reset"
            );
        }
        for label in [Labeled::Unlabeled, Labeled::Pending(FORMAT)] {
            assert_eq!(
                formatted(&media(MEDIA), unit, label),
                Opened {
                    outcome: MetadataOutcome::Open,
                    reads: every_block_twice(unit),
                    writes: vec![0, block],
                },
                "unit {unit}, {label:?}: a blank device formats"
            );
        }
    }
}

#[test]
fn under_the_shared_label_the_open_issues_the_two_nominal_reads_and_formats_over_either_image() {
    for unit in [4096, 8192, 12_288, 16_384] {
        let block = u64::from(unit);
        for store in [media(MEDIA), ruling(true, OTHER), ruling(false, OTHER)] {
            if unit == 4096 && store.borrow()[4096..4104] != [0; 8] {
                continue;
            }
            assert_eq!(
                open(&store, unit, Labeled::Shared, None),
                refused(MetadataOutcome::Unformatted, &[0, block, 0, block]),
                "unit {unit}"
            );
            assert_eq!(
                formatted(&store, unit, Labeled::Shared),
                Opened {
                    outcome: MetadataOutcome::Open,
                    reads: vec![0, block, 0, block],
                    writes: vec![0, block],
                },
                "unit {unit}"
            );
        }
    }
}

#[test]
fn the_own_roots_beside_another_position_s_root_are_refused_ahead_of_their_reset() {
    let mismatch = MetadataOutcome::FormatMismatch;
    for (format, pending) in [(OTHER, MetadataOutcome::OtherDevice), (FORMAT, mismatch)] {
        for (label, ended) in [
            (Labeled::Pending(FORMAT), pending),
            (Labeled::Committed(FORMAT), mismatch),
        ] {
            let store = own_roots(4096);
            let root = atomic_root(16_384, format, Slot::B);
            store.borrow_mut()[16_384..32_768].copy_from_slice(&root);
            assert_eq!(
                unchanged(&store, || open(&store, 4096, label, None)),
                refused(ended, &every_block(4096)),
                "{label:?}"
            );
        }
    }
}

/// In the returned [`own_roots`] fixture, `stale` holds an `OTHER` root one generation below the `FORMAT` root in the other slot.
fn outranked_roots(unit: u32, stale: Slot) -> Media {
    let layout = Layout {
        unit,
        metadata_units: prefix_units_at(unit),
    };
    let lower = Root::reset(
        below() - 1,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    let store = own_roots(unit);
    let mut block = vec![0; unit as usize];
    encode(Crc32c::detect(), layout, OTHER, &lower, stale, &mut block);
    let at = stale.block() as usize * unit as usize;
    store.borrow_mut()[at..at + unit as usize].copy_from_slice(&block);
    store
}

/// With `Committed(FORMAT)`, a cold open scans all candidate positions before writing RESET to both slots, lower-generation `OTHER` slot first. With `Pending(FORMAT)`, the open reads only the two nominal slots, returns `FormatMismatch`, and preserves the medium. At unit 4096 with `Committed(FORMAT)`, a verified root at byte 16,384 takes precedence over RESET: the open preserves the medium and returns `FormatMismatch` for `OTHER` and for `FORMAT`.
#[test]
fn a_lower_root_of_another_id_beside_the_committed_label_s_root_is_reset_over_first_behind_the_other_positions()
 {
    for unit in [4096, 8192, 12_288, 16_384] {
        let block = u64::from(unit);
        for (stale, order) in [(Slot::A, [0, block]), (Slot::B, [block, 0])] {
            assert_eq!(
                open(
                    &outranked_roots(unit, stale),
                    unit,
                    Labeled::Committed(FORMAT),
                    None
                ),
                Opened {
                    outcome: MetadataOutcome::Open,
                    reads: scan_twice(unit),
                    writes: order.to_vec(),
                },
                "unit {unit}, the lower root in {stale:?}"
            );
            let store = outranked_roots(unit, stale);
            assert_eq!(
                unchanged(&store, || open(
                    &store,
                    unit,
                    Labeled::Pending(FORMAT),
                    None
                )),
                refused(MetadataOutcome::FormatMismatch, &[0, block]),
                "unit {unit}, the lower root in {stale:?} under a pending label"
            );
        }
    }
    for format in [OTHER, FORMAT] {
        let store = outranked_roots(4096, Slot::A);
        let root = atomic_root(16_384, format, Slot::B);
        store.borrow_mut()[16_384..32_768].copy_from_slice(&root);
        assert_eq!(
            unchanged(&store, || open(
                &store,
                4096,
                Labeled::Committed(FORMAT),
                None
            )),
            refused(MetadataOutcome::FormatMismatch, &every_block(4096)),
            "a root of {format:?} at byte 16,384"
        );
    }
}

#[test]
fn a_whole_root_of_another_version_beside_the_own_valid_roots_ends_unsupported_ahead_of_their_reset()
 {
    let mut block = atomic_root(16_384, OTHER, Slot::B);
    another_version(&mut block);
    super::super::super::recovery::sealed_tests::reseal(&mut block);
    for label in [Labeled::Pending(FORMAT), Labeled::Committed(FORMAT)] {
        let store = own_roots(4096);
        store.borrow_mut()[16_384..32_768].copy_from_slice(&block);
        let ended = MetadataOutcome::Unsupported {
            slot: Slot::B,
            version: 0x8003,
        };
        assert_eq!(
            unchanged(&store, || open(&store, 4096, label, None)),
            refused(ended, &every_block(4096)),
            "{label:?}"
        );
    }
}

/// The slot B root for a 16,384-byte unit passes header, checksum, and slot-index checks, but the payload decoder
/// rejects `journal: 5..3`.
#[test]
fn a_root_payload_the_decoder_refuses_at_another_position_leaves_the_open_to_the_nominal_pair() {
    let root = Root {
        journal: std::ops::Range { start: 5, end: 3 },
        ..reset()
    };
    let block = root_block(16_384, OTHER, &root, Slot::B);
    for label in [Labeled::Pending(FORMAT), Labeled::Committed(FORMAT)] {
        let store = own_roots(4096);
        store.borrow_mut()[16_384..32_768].copy_from_slice(&block);
        assert_eq!(
            open(&store, 4096, label, None),
            Opened {
                outcome: MetadataOutcome::Open,
                reads: scan_twice(4096),
                writes: vec![0, 4096],
            },
            "{label:?}: the own roots reset"
        );
    }
    for (label, ended, reads) in [
        (
            Labeled::Unlabeled,
            MetadataOutcome::Unformatted,
            every_block_twice(4096),
        ),
        (
            Labeled::Pending(FORMAT),
            MetadataOutcome::Unformatted,
            every_block_twice(4096),
        ),
        (
            Labeled::Committed(FORMAT),
            MetadataOutcome::BlankDevice,
            every_block_twice(4096),
        ),
    ] {
        let store = planted(16_384, &block);
        assert_eq!(
            unchanged(&store, || open(&store, 4096, label, None)),
            refused(ended, &reads),
            "{label:?}: a blank nominal pair"
        );
    }
}

const LONGER: [u32; 4] = [20_480, 24_576, 28_672, 32_768];

fn longer_slot_a_beside_slot_b(len: u32, unit: u32) -> Media {
    use super::super::super::recovery::sealed_tests::reseal;
    let store = own_roots(unit);
    let mut root = atomic_root(len, OTHER, Slot::A);
    another_version(&mut root);
    let (len, at) = (len as usize, unit as usize);
    let mut bytes = store.borrow_mut();
    bytes[..at].copy_from_slice(&root[..at]);
    reseal(&mut bytes[..len]);
    drop(bytes);
    store
}

#[test]
fn a_cold_open_beside_a_whole_slot_a_of_20480_to_32768_bytes_is_refused_with_no_write() {
    let ended = MetadataOutcome::Unsupported {
        slot: Slot::A,
        version: 0x8003,
    };
    for unit in [4096, 8192, 12_288, 16_384] {
        for len in LONGER {
            for label in [Labeled::Pending(FORMAT), Labeled::Committed(FORMAT)] {
                let store = longer_slot_a_beside_slot_b(len, unit);
                let layout = Layout {
                    unit,
                    metadata_units: prefix_units_at(unit),
                };
                let at = unit as usize;
                let slot_b = decode(
                    Crc32c::detect(),
                    layout,
                    &store.borrow()[at..2 * at],
                    Slot::B,
                );
                assert_eq!(
                    slot_b,
                    Ok((FORMAT, reset())),
                    "unit {unit}, slot A of {len} bytes: premise, slot B holds the label's valid root"
                );
                assert_eq!(
                    unchanged(&store, || open(&store, unit, label, None)),
                    refused(ended, &[0, u64::from(unit)]),
                    "unit {unit}, slot A of {len} bytes, {label:?}"
                );
            }
        }
    }
}

#[test]
fn a_cold_open_beside_a_slot_a_of_20480_to_32768_bytes_with_a_failed_checksum_ends_as_its_nominal_pair_decides()
 {
    let ended = MetadataOutcome::Unsupported {
        slot: Slot::A,
        version: 0x8003,
    };
    for unit in [4096, 8192, 12_288, 16_384] {
        let block = u64::from(unit);
        for len in LONGER {
            for label in [Labeled::Pending(FORMAT), Labeled::Committed(FORMAT)] {
                let case = format!("unit {unit}, slot A of {len} bytes, {label:?}");
                let changed = longer_slot_a_beside_slot_b(len, unit);
                changed.borrow_mut()[300] ^= 1;
                let torn = longer_slot_a_beside_slot_b(len, unit);
                torn.borrow_mut()[512..1024].fill(0xA5);
                for store in [changed, torn] {
                    assert_eq!(
                        unchanged(&store, || open(&store, unit, label, None)),
                        refused(ended, &[0, block]),
                        "{case}: a changed byte or sector behind the head"
                    );
                }
                let headless = longer_slot_a_beside_slot_b(len, unit);
                headless.borrow_mut()[..512].fill(0);
                let once = every_block(unit);
                let again = once.iter().filter(|&&at| at != block);
                assert_eq!(
                    open(&headless, unit, label, None),
                    Opened {
                        outcome: MetadataOutcome::Open,
                        reads: once.iter().chain(again).copied().collect(),
                        writes: vec![0, block],
                    },
                    "{case}: the first sector zeroed"
                );
            }
        }
    }
}

fn formatted_over_a_20480_byte_layout(unit: u32, written: usize) -> Media {
    use super::super::super::recovery::sealed_tests::reseal;
    let store = media(MEDIA);
    let mut bytes = store.borrow_mut();
    for slot in [Slot::A, Slot::B] {
        let mut root = atomic_root(20_480, OTHER, slot);
        another_version(&mut root);
        reseal(&mut root);
        let at = slot.block() as usize * 20_480;
        bytes[at..at + 20_480].copy_from_slice(&root);
    }
    let own = written * unit as usize;
    bytes[..own].copy_from_slice(&own_roots(unit).borrow()[..own]);
    drop(bytes);
    store
}

#[test]
fn a_cold_open_behind_each_root_write_of_a_format_over_a_20480_byte_layout_resets_its_own_roots() {
    for unit in [4096, 8192, 12_288, 16_384] {
        let block = u64::from(unit);
        let once = every_block(unit);
        for label in [Labeled::Pending(FORMAT), Labeled::Committed(FORMAT)] {
            assert_eq!(
                open(
                    &formatted_over_a_20480_byte_layout(unit, 1),
                    unit,
                    label,
                    None
                ),
                Opened {
                    outcome: MetadataOutcome::Open,
                    reads: once.iter().chain(once.iter().skip(1)).copied().collect(),
                    writes: vec![block, 0],
                },
                "unit {unit}, {label:?}: behind the first root write"
            );
            assert_eq!(
                open(
                    &formatted_over_a_20480_byte_layout(unit, 2),
                    unit,
                    label,
                    None
                ),
                Opened {
                    outcome: MetadataOutcome::Open,
                    reads: scan_twice(unit),
                    writes: vec![0, block],
                },
                "unit {unit}, {label:?}: behind the second root write"
            );
        }
    }
}

fn longer_slot_a_beside_no_root(len: u32, unit: u32, zeroed: bool) -> Media {
    use super::super::super::recovery::sealed_tests::reseal;
    let store = media(MEDIA);
    let mut root = atomic_root(len, OTHER, Slot::A);
    another_version(&mut root);
    let (len, at) = (len as usize, unit as usize);
    let mut bytes = store.borrow_mut();
    bytes[..at].copy_from_slice(&root[..at]);
    if !zeroed {
        let mut words = crate::storage::seeded::SplitMix64::new(0x510F_B0DE_C0DE_0B0B);
        for word in bytes[at..2 * at].as_chunks_mut::<8>().0 {
            *word = words.next_u64().to_le_bytes();
        }
    }
    reseal(&mut bytes[..len]);
    drop(bytes);
    store
}

#[test]
fn a_cold_open_beside_a_whole_slot_a_of_20480_to_32768_bytes_and_a_slot_b_with_no_root_is_refused_with_no_write_under_each_head()
 {
    let first = Labeled::Committed(super::FIRST);
    let heads = [
        None,
        Some(Head {
            slots: HeadSlots::Zeros,
            first,
        }),
        Some(Head {
            slots: HeadSlots::Roots(OTHER, None),
            first,
        }),
        Some(Head {
            slots: HeadSlots::Other,
            first,
        }),
    ];
    let ended = MetadataOutcome::Unsupported {
        slot: Slot::A,
        version: 0x8003,
    };
    for unit in [4096, 8192, 12_288, 16_384] {
        for len in LONGER {
            for zeroed in [false, true] {
                for label in [
                    Labeled::Unlabeled,
                    Labeled::Pending(FORMAT),
                    Labeled::Committed(FORMAT),
                ] {
                    for head in heads {
                        let store = longer_slot_a_beside_no_root(len, unit, zeroed);
                        assert_eq!(
                            unchanged(&store, || open_refusing(
                                &store,
                                unit,
                                (label, head),
                                None,
                                None
                            )),
                            refused(ended, &[0, u64::from(unit)]),
                            "unit {unit}, slot A of {len} bytes, slot B zeroed {zeroed}, {label:?}, {head:?}"
                        );
                    }
                }
            }
        }
    }
}
