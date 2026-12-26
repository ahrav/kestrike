use super::super::device::sim::media;
use super::super::recovery::{FormatId, Labeled, MetadataOutcome, Root, Slot};
use super::super::volume_fixture::MEDIA;
use super::bootstrap_tests::{FORMAT, LAYOUT, arena, attach_with, over, place, tick, writes};
use super::volume_tests::storage as plain;

const OTHER: FormatId = FormatId([0x5a; 16]);

fn rooted(format: FormatId, generation: u64) -> super::super::device::sim::Media {
    let store = media(MEDIA);
    let root = Root::reset(
        generation,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    place(&store, LAYOUT, format, &root, Slot::A);
    place(&store, LAYOUT, format, &root, Slot::B);
    store
}

fn opened(store: &super::super::device::sim::Media, label: Labeled) -> (MetadataOutcome, usize) {
    opened_at(store, label, None)
}

/// With `fault = Some(start)`, `opened_at` fails the first matching read at device byte offset `start` with
/// `DeviceStatus::Kernel(-5)`.
fn opened_at(
    store: &super::super::device::sim::Media,
    label: Labeled,
    fault: Option<u64>,
) -> (MetadataOutcome, usize) {
    let (outcome, commands) = attached(store, label, fault);
    let writes = (commands.iter())
        .filter(|(operation, _)| *operation == super::super::device::Operation::Write)
        .count();
    (outcome, writes)
}

fn attached(
    store: &super::super::device::sim::Media,
    label: Labeled,
    fault: Option<u64>,
) -> (MetadataOutcome, Vec<(super::super::device::Operation, u64)>) {
    use super::super::device::sim::{Captured, Fault};
    use super::super::device::{DeviceStatus, Operation};
    use super::bootstrap_tests::submitted;
    let arena = arena();
    let storage = plain(2);
    let (disk, control) = over(store);
    let session = crate::storage::session_at(1, 7);
    let authority = crate::storage::ServingAuthority::fixture_under(session).labeled(label);
    let mut volume = attach_with(&storage, &arena, disk, authority);
    let mut faulted = fault.is_none();
    for _ in 0..256 {
        if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        if !faulted
            && let Some(&(token, _)) = submitted(&control, Operation::Read)
                .iter()
                .find(|(_, start)| Some(*start) == fault)
        {
            control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
            faulted = true;
        }
        tick(&mut volume, &control);
    }
    assert!(faulted, "the planted fault met its read");
    let outcome = volume.metadata_outcome();
    assert_ne!(
        outcome,
        MetadataOutcome::Bootstrapping,
        "the bootstrap ends"
    );
    for _ in 0..8 {
        tick(&mut volume, &control);
    }
    if outcome != MetadataOutcome::Unformatted && outcome != MetadataOutcome::Open {
        assert!(storage.is_closed(), "{label:?}: a refusal closes admission");
    }
    let commands = (control.capture().events.iter())
        .filter_map(|event| match *event {
            Captured::Submitted {
                operation, device, ..
            } if matches!(operation, Operation::Read | Operation::Write) => {
                Some((operation, device.start()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        commands
            .iter()
            .filter(|(operation, _)| *operation == Operation::Write)
            .count(),
        writes(&control).len(),
        "premise: the capture holds every write"
    );
    (outcome, commands)
}

fn below() -> u64 {
    crate::storage::session_at(1, 7).get() - 1
}

#[test]
fn a_device_with_other_valid_roots_ends_other_device_with_no_write() {
    let stale = crate::storage::session_at(1, 7).get();
    for generation in [below(), stale] {
        for label in [
            Labeled::Unlabeled,
            Labeled::Pending(FORMAT),
            Labeled::Committed(FORMAT),
        ] {
            let format = match label {
                Labeled::Unlabeled => FORMAT,
                _ => OTHER,
            };
            let store = rooted(format, generation);
            let before = store.borrow().clone();
            assert_eq!(
                opened(&store, label),
                (MetadataOutcome::OtherDevice, 0),
                "{label:?} at {generation}"
            );
            assert!(*store.borrow() == before, "{label:?}: the media unchanged");
        }
    }
}

#[test]
fn a_blank_device_under_a_committed_label_ends_blank_device_with_no_write() {
    let store = media(MEDIA);
    let before = store.borrow().clone();
    assert_eq!(
        opened(&store, Labeled::Committed(FORMAT)),
        (MetadataOutcome::BlankDevice, 0)
    );
    assert!(*store.borrow() == before, "the media unchanged");
    for label in [
        Labeled::Unlabeled,
        Labeled::Pending(FORMAT),
        Labeled::Shared,
    ] {
        assert_eq!(
            opened(&media(MEDIA), label),
            (MetadataOutcome::Unformatted, 0),
            "{label:?}: a blank device waits for its labeled format"
        );
    }
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
mod grids {
    use super::super::super::device::BlockWrite;
    use super::super::super::recovery::label_tests::grids::{
        COLD_COMMITTED, COLD_PENDING, COLD_UNLABELED, Grid, Held, cell, handed_out, outcome, pairs,
        slot,
    };
    use super::super::super::volume_fixture::OneBlock;
    use super::*;

    const UNIT: usize = LAYOUT.unit as usize;

    fn holds(label: Labeled, grid: &Grid) {
        for (held_a, held_b) in pairs() {
            let store = media(MEDIA);
            let mut fault = None;
            for (at, held) in [(Slot::B, held_b), (Slot::A, held_a)] {
                let start = at.block() as usize * UNIT;
                let formats = (FORMAT, OTHER);
                match slot(held, formats, below(), LAYOUT.metadata_units, at, UNIT) {
                    Some(bytes) => store.borrow_mut()[start..start + UNIT].copy_from_slice(&bytes),
                    None => fault = Some(start as u64),
                }
            }
            assert_eq!(
                fault.is_some(),
                [held_a, held_b].contains(&Held::Unread),
                "premise: an unread slot is a read that fails"
            );
            let before = store.borrow().clone();
            let ended = outcome(cell(grid, held_a, held_b));
            let writes = match ended {
                MetadataOutcome::Open => 2,
                _ => 0,
            };
            assert_eq!(
                opened_at(&store, label, fault),
                (ended, writes),
                "{label:?}: {held_a:?} in slot A, {held_b:?} in slot B"
            );
            assert_eq!(
                *store.borrow() == before,
                writes == 0,
                "{label:?}: {held_a:?} in slot A, {held_b:?} in slot B: the medium"
            );
        }
    }

    #[test]
    fn a_cold_attach_under_a_committed_label_ends_every_pair_of_slots_as_its_grid_states() {
        holds(Labeled::Committed(FORMAT), &COLD_COMMITTED);
    }

    #[test]
    fn a_cold_attach_over_a_disk_whose_first_4_or_16_kib_alone_read_zero_writes_nothing_until_its_root_area_is_zeroed()
     {
        let label = Labeled::Committed(FORMAT);
        let unread_b = MetadataOutcome::SlotUnreadable { slot: Slot::B };
        for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
            let sealed = write == BlockWrite::Sealed;
            let _facts = sealed.then(|| OneBlock::hold(write));
            for (zeros, ended) in [(4096, unread_b), (16_384, MetadataOutcome::BlankDevice)] {
                let store = media(MEDIA);
                let len = store.borrow().len();
                let disk = handed_out(zeros, len);
                store.borrow_mut().copy_from_slice(&disk);
                assert_eq!(
                    opened(&store, label),
                    (ended, 0),
                    "{write:?}: {zeros} bytes"
                );
                assert!(*store.borrow() == disk, "{write:?}: the medium unchanged");
                store.borrow_mut()[..32_768].fill(0);
                assert_eq!(
                    opened(&store, label),
                    (MetadataOutcome::BlankDevice, 0),
                    "{write:?}: {zeros} bytes, then a zeroed root area"
                );
                store.borrow_mut().copy_from_slice(&disk);
                assert_eq!(
                    opened(&store, Labeled::Pending(FORMAT)),
                    (MetadataOutcome::Unformatted, 0),
                    "{write:?}: {zeros} bytes under a pending label wait for their format"
                );
            }
        }
    }

    #[test]
    fn a_cold_attach_under_a_pending_label_and_under_none_ends_every_pair_of_slots_as_its_grid_states()
     {
        holds(Labeled::Pending(FORMAT), &COLD_PENDING);
        holds(Labeled::Unlabeled, &COLD_UNLABELED);
    }
}

#[test]
fn the_own_device_under_a_pending_or_committed_label_resets_over_its_roots() {
    for label in [
        Labeled::Pending(FORMAT),
        Labeled::Committed(FORMAT),
        Labeled::Shared,
    ] {
        let store = rooted(FORMAT, below());
        assert_eq!(
            opened(&store, label),
            (MetadataOutcome::Open, 2),
            "{label:?}"
        );
    }
}

#[test]
fn a_sealed_cold_attach_under_a_label_reads_the_longer_layouts_slot_b_before_its_label_refusal() {
    use super::super::device::BlockWrite;
    use super::super::volume_fixture::OneBlock;
    use super::sealed_sim_tests::{planted, refusals, wide_root};
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let unit = 8192;
    for other_version in [false, true] {
        let mut slot_a = wide_root(unit, other_version, Slot::A);
        slot_a[5000] ^= 1;
        let store = planted(0, &slot_a);
        let whole_b = wide_root(unit, other_version, Slot::B);
        store.borrow_mut()[unit as usize..2 * unit as usize].copy_from_slice(&whole_b);
        let before = store.borrow().clone();
        for label in [
            Labeled::Unlabeled,
            Labeled::Pending(FORMAT),
            Labeled::Committed(FORMAT),
            Labeled::Committed(OTHER),
        ] {
            assert_eq!(
                opened(&store, label),
                (refusals(other_version, Slot::B), 0),
                "{label:?}, another version {other_version}"
            );
            assert!(
                *store.borrow() == before,
                "{label:?}: the media is unchanged"
            );
        }
    }
}

#[test]
fn a_sealed_cold_attach_under_a_label_decides_its_label_once_the_scan_finds_no_whole_root() {
    use super::super::device::BlockWrite;
    use super::super::volume_fixture::OneBlock;
    use super::sealed_sim_tests::{place_sectored, refusals, wide_root};
    use Labeled::{Committed, Pending, Unlabeled};
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let root = Root::reset(
        below(),
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    let sealed = |format: FormatId| {
        let store = media(MEDIA);
        place_sectored(&store, format, &root, Slot::A);
        place_sectored(&store, format, &root, Slot::B);
        store
    };
    let refuses = |store: &super::super::device::sim::Media, label, fault, ended| {
        let before = store.borrow().clone();
        assert_eq!(opened_at(store, label, fault), (ended, 0), "{label:?}");
        assert!(
            *store.borrow() == before,
            "{label:?}: the media is unchanged"
        );
    };
    refuses(
        &media(MEDIA),
        Committed(FORMAT),
        None,
        MetadataOutcome::BlankDevice,
    );
    for label in [Unlabeled, Pending(FORMAT)] {
        assert_eq!(
            opened(&media(MEDIA), label),
            (MetadataOutcome::Unformatted, 0),
            "{label:?}"
        );
    }
    for (label, format) in [
        (Unlabeled, FORMAT),
        (Pending(FORMAT), OTHER),
        (Committed(FORMAT), OTHER),
    ] {
        refuses(&sealed(format), label, None, MetadataOutcome::OtherDevice);
    }
    for label in [Pending(FORMAT), Committed(FORMAT)] {
        let store = sealed(FORMAT);
        let (outcome, commands) = attached(&store, label, None);
        let scanned = [0, 4096]
            .into_iter()
            .chain(super::sealed_sim_tests::CANDIDATES)
            .map(|start| (super::super::device::Operation::Read, start));
        let reset = [0, 4096].map(|start| (super::super::device::Operation::Write, start));
        assert_eq!(
            (outcome, commands),
            (MetadataOutcome::Open, scanned.chain(reset).collect()),
            "{label:?}: the own roots reset behind the read of each slot B candidate"
        );
        let session = crate::storage::session_at(1, 7).get();
        let reset = Root {
            generation: session,
            sequence: 0,
            history: session,
            incarnation: session,
            journal: 0..0,
            clock: crate::storage::TEST_CLOCK.encode(),
            feed: crate::storage::TEST_FEED.encode(),
        };
        let versions = [0, 4096].map(|at| [store.borrow()[at + 8], store.borrow()[at + 9]]);
        assert_eq!(
            (
                versions,
                super::super::volume_fixture::decoded_roots(&store, LAYOUT),
            ),
            (
                [[0x05, 0x80]; 2],
                [Some((FORMAT, reset.clone())), Some((FORMAT, reset))],
            ),
            "{label:?}: each written slot holds the session's sealed RESET root under the label's ID"
        );
    }
    let beside = media(MEDIA);
    place_sectored(&beside, FORMAT, &root, Slot::A);
    beside.borrow_mut()[8192..16_384].copy_from_slice(&wide_root(8192, false, Slot::B));
    refuses(&beside, Unlabeled, None, refusals(false, Slot::B));
    refuses(
        &media(MEDIA),
        Committed(FORMAT),
        Some(12_288),
        MetadataOutcome::SlotUnreadable { slot: Slot::B },
    );
}

#[path = "label_position_tests.rs"]
mod positions;
