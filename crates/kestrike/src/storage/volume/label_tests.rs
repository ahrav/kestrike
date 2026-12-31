use super::super::device::sim::media;
use super::super::recovery::{FormatId, Head, HeadSlots, Labeled, MetadataOutcome, Root, Slot};
use super::super::volume_fixture::MEDIA;
use super::bootstrap_tests::{FORMAT, LAYOUT, arena, attach_with, over, place, run, tick, writes};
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
    use super::super::device::DeviceStatus;
    use super::super::device::sim::Fault;
    let mut left = fault;
    let ended = faulted(store, label, |_, start| {
        let met = left == Some(start);
        left = left.filter(|_| !met);
        met.then_some(Fault::Status(DeviceStatus::Kernel(-5)))
    });
    assert!(left.is_none(), "the planted fault met its read");
    ended
}

/// During a cold attach under `label`, `faulted` calls `plant` once per bootstrap read with the read's zero-based
/// submission index and device byte offset.
fn faulted(
    store: &super::super::device::sim::Media,
    label: Labeled,
    plant: impl FnMut(usize, u64) -> Option<super::super::device::sim::Fault>,
) -> (MetadataOutcome, Vec<(super::super::device::Operation, u64)>) {
    faulted_under(store, (label, None), plant)
}

fn faulted_under(
    store: &super::super::device::sim::Media,
    (label, head): (Labeled, Option<Head>),
    mut plant: impl FnMut(usize, u64) -> Option<super::super::device::sim::Fault>,
) -> (MetadataOutcome, Vec<(super::super::device::Operation, u64)>) {
    use super::super::device::Operation;
    use super::super::device::sim::Captured;
    use super::bootstrap_tests::submitted;
    let arena = arena();
    let storage = plain(2);
    let (disk, control) = over(store);
    let session = crate::storage::session_at(1, 7);
    let authority = crate::storage::ServingAuthority::fixture_under(session)
        .labeled(label)
        .headed(head);
    let mut volume = attach_with(&storage, &arena, disk, authority);
    let mut asked = 0;
    for _ in 0..256 {
        if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        let reads = submitted(&control, Operation::Read);
        for (nth, &(token, start)) in reads.iter().enumerate().skip(asked) {
            if let Some(fault) = plant(nth, start) {
                control.fault(token, fault);
            }
        }
        asked = reads.len();
        tick(&mut volume, &control);
    }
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

/// `place_lower_root` writes to `stale` a RESET root of `format` one generation below the root in the other nominal slot, under the 4,096-byte atomic layout whose prefix that root records.
pub(crate) fn place_lower_root(
    store: &super::super::device::sim::Media,
    format: FormatId,
    stale: Slot,
) {
    use super::super::record::Crc32c;
    use super::super::recovery::{Layout, encode};
    let kept = stale.other().block() as usize * 4096;
    let recorded = store.borrow()[kept + 16..kept + 24].try_into();
    let layout = Layout {
        unit: 4096,
        metadata_units: u64::from_le_bytes(recorded.expect("eight bytes")),
    };
    let roots = super::super::volume_fixture::decoded_roots(store, layout);
    let Some((_, root)) = &roots[stale.other().block() as usize] else {
        panic!("premise: the other nominal slot holds a valid root");
    };
    let lower = Root::reset(
        root.generation - 1,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    let mut block = vec![0; 4096];
    encode(Crc32c::detect(), layout, format, &lower, stale, &mut block);
    let at = stale.block() as usize * 4096;
    store.borrow_mut()[at..at + 4096].copy_from_slice(&block);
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
    use super::super::super::device::{BlockWrite, Operation};
    use super::super::super::recovery::label_tests::grids::{
        COLD_COMMITTED, COLD_PENDING, COLD_UNLABELED, Grid, Held, cell, handed_out, held_over,
        outcome, pairs, root, slot,
    };
    use super::super::super::volume_fixture::OneBlock;
    use super::super::sealed_sim_tests::{sectored, wide_root};
    use super::*;

    const UNIT: usize = LAYOUT.unit as usize;

    fn image(held: Held, generation: u64, at: Slot, write: BlockWrite) -> Option<Vec<u8>> {
        let formats = (FORMAT, OTHER);
        match write {
            BlockWrite::Atomic => slot(held, formats, generation, LAYOUT.metadata_units, at, UNIT),
            BlockWrite::Sealed => {
                let (clock, feed) = (crate::storage::TEST_CLOCK, crate::storage::TEST_FEED);
                let reset = Root::reset(generation, clock.encode(), feed.encode());
                let of = |format| sectored(LAYOUT.metadata_units, format, &reset, at);
                held_over(held, of(FORMAT), of(OTHER))
            }
        }
    }

    fn holds(label: Labeled, grid: &Grid) {
        for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
            let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
            holds_on(write, label, grid);
        }
    }

    fn holds_on(write: BlockWrite, label: Labeled, grid: &Grid) {
        for (held_a, held_b) in pairs() {
            let store = media(MEDIA);
            let mut fault = None;
            for (at, held) in [(Slot::B, held_b), (Slot::A, held_a)] {
                let start = at.block() as usize * UNIT;
                match image(held, below(), at, write) {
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
                "{write:?}, {label:?}: {held_a:?} in slot A, {held_b:?} in slot B"
            );
            assert_eq!(
                *store.borrow() == before,
                writes == 0,
                "{write:?}, {label:?}: {held_a:?} in slot A, {held_b:?} in slot B: the medium"
            );
        }
    }

    #[test]
    fn a_cold_attach_over_another_device_s_root_pair_reads_the_own_root_at_another_position() {
        let far = root(FORMAT, below(), LAYOUT.metadata_units, Slot::B, 16_384);
        far_root(BlockWrite::Atomic, 16_384, &far);
        let _facts = OneBlock::hold(BlockWrite::Sealed);
        far_root(BlockWrite::Sealed, 8192, &wide_root(8192, false, Slot::B));
    }

    type Image<'a> = (&'a [(FormatId, usize)], Option<u64>, MetadataOutcome);

    #[test]
    fn a_cold_attach_over_a_damaged_root_at_another_position_reads_neither_another_nor_a_blank_device()
     {
        let damaged = MetadataOutcome::SlotUnreadable { slot: Slot::B };
        for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
            let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
            for (held_a, held_b, lost) in [
                (Held::Zero, Held::Zero, MetadataOutcome::BlankDevice),
                (Held::Other, Held::Zero, MetadataOutcome::OtherDevice),
                (Held::Zero, Held::Other, MetadataOutcome::OtherDevice),
                (Held::Other, Held::Other, MetadataOutcome::OtherDevice),
            ] {
                for unit in [8192, 12_288, 16_384] {
                    let far = root(FORMAT, below(), LAYOUT.metadata_units, Slot::B, unit);
                    for (flipped, ended) in [(unit - 1, damaged), (9, damaged), (0, lost)] {
                        let store = media(MEDIA);
                        for (at, held) in [(Slot::A, held_a), (Slot::B, held_b)] {
                            let start = at.block() as usize * UNIT;
                            let bytes = image(held, below(), at, write).expect("bytes");
                            store.borrow_mut()[start..start + UNIT].copy_from_slice(&bytes);
                        }
                        store.borrow_mut()[unit..2 * unit].copy_from_slice(&far);
                        store.borrow_mut()[unit + flipped] ^= 1;
                        let before = store.borrow().clone();
                        let row = format!(
                            "{write:?}: {held_a:?} in A, {held_b:?} in B, byte {flipped} of the root at {unit}"
                        );
                        assert_eq!(
                            opened(&store, Labeled::Committed(FORMAT)),
                            (ended, 0),
                            "{row}"
                        );
                        assert!(*store.borrow() == before, "{row}: the medium");
                    }
                }
            }
        }
    }

    #[test]
    fn a_cold_attach_reads_the_own_root_behind_another_device_s_root_at_two_other_positions() {
        let label = Labeled::Committed(FORMAT);
        let (mismatch, other) = (
            MetadataOutcome::FormatMismatch,
            MetadataOutcome::OtherDevice,
        );
        let unread = MetadataOutcome::SlotUnreadable { slot: Slot::B };
        let rows: [Image<'_>; 10] = [
            (&[(FORMAT, 8192)], None, mismatch),
            (&[(FORMAT, 12_288)], None, mismatch),
            (&[(FORMAT, 16_384)], None, mismatch),
            (&[(OTHER, 8192), (FORMAT, 16_384)], None, mismatch),
            (&[(FORMAT, 8192), (OTHER, 16_384)], None, mismatch),
            (&[(OTHER, 8192), (OTHER, 16_384)], None, other),
            (&[(OTHER, 8192)], Some(16_384), unread),
            (&[(OTHER, 8192), (FORMAT, 16_384)], Some(12_288), unread),
            (&[(OTHER, 8192), (FORMAT, 16_384)], Some(16_384), unread),
            (&[(OTHER, 8192), (FORMAT, 16_384)], Some(20_480), unread),
        ];
        for (held_a, held_b) in [
            (Held::Zero, Held::Zero),
            (Held::Other, Held::Zero),
            (Held::Zero, Held::Other),
            (Held::Other, Held::Other),
        ] {
            for (roots, fault, ended) in rows {
                let store = media(MEDIA);
                for (at, held) in [(Slot::A, held_a), (Slot::B, held_b)] {
                    let start = at.block() as usize * UNIT;
                    let bytes = image(held, below(), at, BlockWrite::Atomic).expect("bytes");
                    store.borrow_mut()[start..start + UNIT].copy_from_slice(&bytes);
                }
                for &(format, unit) in roots {
                    let far = root(format, below(), LAYOUT.metadata_units, Slot::B, unit);
                    store.borrow_mut()[unit..2 * unit].copy_from_slice(&far);
                }
                let before = store.borrow().clone();
                let row = format!("{held_a:?}, {held_b:?}, then {roots:?} with {fault:?} unread");
                assert_eq!(opened_at(&store, label, fault), (ended, 0), "{row}");
                assert!(*store.borrow() == before, "{row}: the medium");
            }
        }
    }

    fn far_root(write: BlockWrite, at_far: usize, far: &[u8]) {
        let label = Labeled::Committed(FORMAT);
        let stale = crate::storage::session_at(1, 7).get();
        for (held_a, held_b) in [
            (Held::Other, Held::Zero),
            (Held::Zero, Held::Other),
            (Held::Other, Held::Other),
        ] {
            for generation in [below(), stale] {
                let store = media(MEDIA);
                for (at, held) in [(Slot::A, held_a), (Slot::B, held_b)] {
                    let start = at.block() as usize * UNIT;
                    let bytes = image(held, generation, at, write).expect("bytes");
                    store.borrow_mut()[start..start + UNIT].copy_from_slice(&bytes);
                }
                let row = format!("{write:?}: {held_a:?} in A, {held_b:?} in B at {generation}");
                assert_eq!(
                    opened(&store, label),
                    (MetadataOutcome::OtherDevice, 0),
                    "{row}: no root of the label at another position"
                );
                assert_eq!(
                    opened_at(&store, label, Some(at_far as u64)),
                    (MetadataOutcome::SlotUnreadable { slot: Slot::B }, 0),
                    "{row}: another position unread"
                );
                store.borrow_mut()[at_far..at_far + far.len()].copy_from_slice(far);
                let before = store.borrow().clone();
                assert_eq!(
                    opened(&store, label),
                    (MetadataOutcome::FormatMismatch, 0),
                    "{row}: the label's own root at byte {at_far}"
                );
                assert!(*store.borrow() == before, "{row}: the medium");
            }
        }
    }

    #[test]
    fn a_cold_attach_under_a_committed_label_ends_every_pair_of_slots_as_its_grid_states() {
        holds(Labeled::Committed(FORMAT), &COLD_COMMITTED);
    }

    #[test]
    fn a_cold_attach_over_a_disk_whose_first_4_or_16_kib_alone_read_zero_writes_nothing_and_its_zeroed_root_area_reads_blank()
     {
        let label = Labeled::Committed(FORMAT);
        let unread_b = MetadataOutcome::SlotUnreadable { slot: Slot::B };
        for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
            let sealed = write == BlockWrite::Sealed;
            let _facts = sealed.then(|| OneBlock::hold(write));
            let every_position = attached(&media(MEDIA), label, None).1;
            assert_eq!(
                every_position.contains(&(Operation::Read, 20_480)),
                !sealed,
                "{write:?}: premise: an atomic area reads the slots of every layout"
            );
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

const READ: super::super::device::Operation = super::super::device::Operation::Read;

fn read_of(
    session: &crate::storage::Session,
    label: Option<(crate::failover::records::LabelState, FormatId)>,
) -> crate::storage::store::Read<crate::failover::records::ShardRecord> {
    let label = label.map(|(state, id)| crate::failover::records::Label { state, id });
    crate::storage::store_tests::labeled_read(session, label)
}

/// The current tenure's pending-label read authorizes formatting and supplies the format ID for both roots. Refused requests leave the media unchanged across subsequent ticks.
#[test]
fn a_labeled_volume_formats_only_under_a_read_of_its_tenure_s_pending_label() {
    use super::super::volume_fixture::{decoded_roots, fixture_format};
    use crate::failover::records::LabelState::{Committed, Pending};
    for attached in [Labeled::Unlabeled, Labeled::Pending(FORMAT)] {
        let arena = arena();
        let store = media(MEDIA);
        let storage = plain(2);
        let (disk, control) = over(&store);
        let session = crate::storage::session_at(1, 7);
        let refused = [
            read_of(&crate::storage::session_at(1, 8), Some((Pending, OTHER))),
            read_of(&session, Some((Committed, OTHER))),
            read_of(&session, None),
        ];
        let pending = read_of(&session, Some((Pending, OTHER)));
        let authority = crate::storage::ServingAuthority::fixture_under(session).labeled(attached);
        let mut volume = attach_with(&storage, &arena, disk, authority);
        let unformatted = Err(MetadataOutcome::Unformatted);
        assert_eq!(run(&mut volume, &control), MetadataOutcome::Unformatted);
        let before = store.borrow().clone();
        assert_eq!(volume.format(), unformatted, "{attached:?}");
        assert_eq!(
            volume.format_from(fixture_format),
            unformatted,
            "{attached:?}"
        );
        for read in &refused {
            assert_eq!(
                volume.format_under(read),
                unformatted,
                "{attached:?}: {read:?}"
            );
        }
        for _ in 0..8 {
            tick(&mut volume, &control);
        }
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Unformatted);
        assert!(
            writes(&control).is_empty(),
            "{attached:?}: a refused format stages no RESET"
        );
        assert!(
            *store.borrow() == before,
            "{attached:?}: both root slots keep their bytes"
        );
        assert_eq!(volume.format_under(&pending), Ok(()), "{attached:?}");
        assert_eq!(run(&mut volume, &control), MetadataOutcome::Open);
        let formats = decoded_roots(&store, LAYOUT).map(|root| root.map(|(format, _)| format));
        assert_eq!(
            (formats, volume.format_id()),
            ([Some(OTHER); 2], Some(OTHER)),
            "{attached:?}: both roots carry the ID of the read's pending label"
        );
    }
}

/// The current tenure's committed-label read of the volume's format ID authorizes replay. Refused requests leave the readiness at `Loaded`.
#[test]
fn a_labeled_volume_begins_replay_only_under_a_read_of_its_tenure_s_committed_label_of_its_format()
{
    use super::super::readiness::{ReadinessError, State};
    use crate::failover::records::LabelState::{Committed, Pending};
    for attached in [
        Labeled::Unlabeled,
        Labeled::Pending(FORMAT),
        Labeled::Committed(FORMAT),
    ] {
        let arena = arena();
        let store = match attached {
            Labeled::Unlabeled => media(MEDIA),
            _ => rooted(FORMAT, below()),
        };
        let storage = plain(2);
        let (disk, control) = over(&store);
        let session = crate::storage::session_at(1, 7);
        let refused = [
            read_of(&session, Some((Pending, FORMAT))),
            read_of(&session, Some((Committed, OTHER))),
            read_of(&crate::storage::session_at(1, 8), Some((Committed, FORMAT))),
            read_of(&session, None),
        ];
        let committed = read_of(&session, Some((Committed, FORMAT)));
        let authority = crate::storage::ServingAuthority::fixture_under(session).labeled(attached);
        let mut volume = attach_with(&storage, &arena, disk, authority);
        if run(&mut volume, &control) == MetadataOutcome::Unformatted {
            assert_eq!(volume.format_under(&refused[0]), Ok(()), "{attached:?}");
        }
        assert_eq!(run(&mut volume, &control), MetadataOutcome::Open);
        assert_eq!(
            (volume.format_id(), volume.readiness()),
            (Some(FORMAT), State::Loaded),
            "premise, {attached:?}: a loaded volume whose roots carry FORMAT"
        );
        let feed = storage.feed_contract();
        let not_ready = Err(ReadinessError::NotReady);
        assert_eq!(volume.begin_replay(feed, 0), not_ready, "{attached:?}");
        for read in &refused {
            assert_eq!(
                volume.begin_replay_under(read, feed, 0),
                not_ready,
                "{attached:?}: {read:?}"
            );
        }
        assert_eq!(volume.readiness(), State::Loaded, "{attached:?}");
        assert_eq!(
            volume.begin_replay_under(&committed, feed, 0),
            Ok(State::Live),
            "{attached:?}"
        );
    }
}

/// `ATOMIC_SCAN` lists device byte offsets in cold-attach read order after the two nominal slots.
const ATOMIC_SCAN: [u64; 6] = [8192, 12_288, 16_384, 20_480, 24_576, 28_672];

fn reads_at(commands: &[(super::super::device::Operation, u64)], start: u64) -> usize {
    let reads = commands.iter().filter(|command| **command == (READ, start));
    reads.count()
}

fn own_roots(sealed: bool) -> super::super::device::sim::Media {
    if !sealed {
        return rooted(FORMAT, below());
    }
    let root = Root::reset(
        below(),
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    let store = media(MEDIA);
    super::sealed_sim_tests::place_sectored(&store, FORMAT, &root, Slot::A);
    super::sealed_sim_tests::place_sectored(&store, FORMAT, &root, Slot::B);
    store
}

#[test]
fn a_blank_device_is_unformatted_under_no_label_or_a_pending_one_behind_a_second_read_of_each_nominal_slot()
 {
    use super::super::device::BlockWrite;
    use super::super::volume_fixture::OneBlock;
    for sealed in [false, true] {
        let _facts = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
        let scan: &[u64] = match sealed {
            true => &super::sealed_sim_tests::CANDIDATES,
            false => &ATOMIC_SCAN,
        };
        let once: Vec<_> = [0, 4096].into_iter().chain(scan.iter().copied()).collect();
        let twice: Vec<_> = (once.iter().chain(&once))
            .map(|&start| (READ, start))
            .collect();
        for label in [Labeled::Unlabeled, Labeled::Pending(FORMAT)] {
            assert_eq!(
                attached(&media(MEDIA), label, None),
                (MetadataOutcome::Unformatted, twice.clone()),
                "{label:?}, sealed {sealed}: each nominal slot and each scanned block is read a second time behind the scan"
            );
        }
        let (outcome, commands) = attached(&media(MEDIA), Labeled::Shared, None);
        let shared = match sealed {
            true => twice.clone(),
            false => vec![(READ, 0), (READ, 4096), (READ, 0), (READ, 4096)],
        };
        assert_eq!(
            (outcome, commands),
            (MetadataOutcome::Unformatted, shared),
            "the shared label, sealed {sealed}: a sealed area's scan is read twice, and an atomic area reads its two nominal slots twice"
        );
        let (outcome, commands) = attached(&media(MEDIA), Labeled::Committed(FORMAT), None);
        assert_eq!(
            (outcome, commands),
            (MetadataOutcome::BlankDevice, twice),
            "a committed label, sealed {sealed}: the refusal follows two readings of each block"
        );
    }
}

#[test]
fn a_start_that_misreads_both_nominal_slots_once_ends_slot_unreadable_with_no_write() {
    use super::super::device::BlockWrite;
    use super::super::device::sim::Fault;
    use super::super::volume_fixture::OneBlock;
    for sealed in [false, true] {
        let _facts = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
        for label in [Labeled::Unlabeled, Labeled::Pending(FORMAT)] {
            let store = own_roots(sealed);
            let before = store.borrow().clone();
            let (outcome, commands) = faulted(&store, label, |nth, _| {
                (nth < 2).then_some(Fault::CorruptSuccess)
            });
            assert_eq!(
                outcome,
                MetadataOutcome::SlotUnreadable { slot: Slot::A },
                "{label:?}, sealed {sealed}: slot A's two readings differ"
            );
            assert_eq!(
                (reads_at(&commands, 0), reads_at(&commands, 4096)),
                (2, 1),
                "{label:?}, sealed {sealed}: the bootstrap ends at slot A's second read"
            );
            assert_eq!(commands.last(), Some(&(READ, 0)), "{label:?}: no write");
            assert!(*store.borrow() == before, "{label:?}: the media unchanged");
        }
    }
}

#[test]
fn a_second_reading_that_fails_or_differs_ends_slot_unreadable_at_its_slot_with_no_write() {
    use super::super::device::DeviceStatus;
    use super::super::device::sim::Fault;
    let failed = Fault::Status(DeviceStatus::Kernel(-5));
    let second = |start: u64, fault: Fault| {
        let mut met = 0;
        move |_: usize, at: u64| {
            met += usize::from(at == start);
            (at == start && met == 2).then_some(fault)
        }
    };
    for (start, slot) in [(0, Slot::A), (4096, Slot::B)] {
        let store = media(MEDIA);
        let (outcome, commands) = faulted(&store, Labeled::Pending(FORMAT), second(start, failed));
        assert_eq!(outcome, MetadataOutcome::SlotUnreadable { slot });
        assert_eq!(commands.last(), Some(&(READ, start)), "{slot:?}: no write");
        assert!(
            store.borrow().iter().all(|&byte| byte == 0),
            "{slot:?}: the media unchanged"
        );
    }
    let store = own_roots(false);
    let before = store.borrow().clone();
    let mut misread_a = second(0, Fault::CorruptSuccess);
    let (outcome, commands) = faulted(&store, Labeled::Pending(FORMAT), |nth, at| {
        let again = misread_a(nth, at);
        again.or((nth < 2).then_some(Fault::CorruptSuccess))
    });
    assert_eq!(
        outcome,
        MetadataOutcome::SlotUnreadable { slot: Slot::B },
        "slot A's readings agree and slot B's differ"
    );
    assert_eq!(commands.last(), Some(&(READ, 4096)), "no write");
    assert!(*store.borrow() == before, "the media unchanged");
}

#[test]
fn a_session_at_the_label_s_root_ends_stale_session_beside_a_lower_root_of_another_id() {
    let session = crate::storage::session_at(1, 7).get();
    let root = |generation| {
        Root::reset(
            generation,
            crate::storage::TEST_CLOCK.encode(),
            crate::storage::TEST_FEED.encode(),
        )
    };
    for lower in [Slot::A, Slot::B] {
        let store = media(MEDIA);
        place(&store, LAYOUT, OTHER, &root(session - 1), lower);
        place(&store, LAYOUT, FORMAT, &root(session), lower.other());
        let before = store.borrow().clone();
        assert_eq!(
            opened(&store, Labeled::Committed(FORMAT)),
            (MetadataOutcome::StaleSession, 0),
            "the lower root in {lower:?}"
        );
        assert!(*store.borrow() == before, "{lower:?}: the media unchanged");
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
    for (label, held) in [
        (Pending(FORMAT), false),
        (Committed(FORMAT), false),
        (Pending(FORMAT), true),
        (Committed(FORMAT), true),
    ] {
        let store = sealed(FORMAT);
        let fill = b"\xA5NOBYTE\x5A".repeat(512);
        if held {
            store.borrow_mut()[12_288..16_384].copy_from_slice(&fill);
        }
        let (outcome, commands) = attached(&store, label, None);
        let candidates = || {
            let reads = |start| 1 + usize::from(held && start == 12_288);
            let each = super::sealed_sim_tests::CANDIDATES.into_iter();
            each.flat_map(move |start| std::iter::repeat_n(start, reads(start)))
        };
        let scanned = [0, 4096]
            .into_iter()
            .chain(candidates())
            .chain(candidates())
            .map(|start| (super::super::device::Operation::Read, start));
        let reset = [0, 4096].map(|start| (super::super::device::Operation::Write, start));
        assert_eq!(
            (outcome, commands),
            (MetadataOutcome::Open, scanned.chain(reset).collect()),
            "{label:?}: the own roots reset behind two reads of each slot B candidate, and behind two more of a candidate that holds the fill of a first probe read ({held})"
        );
        assert!(
            !held || store.borrow()[12_288..16_384] == fill[..],
            "{label:?}: the candidate keeps its bytes"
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
    let (blank, mut unmoved) = (media(MEDIA), 0);
    let ended = faulted(&blank, Committed(FORMAT), |_, start| {
        use super::super::device::DeviceStatus;
        let met = start == 12_288 && unmoved < 2;
        unmoved += usize::from(met);
        met.then_some(super::super::device::sim::Fault::Status(
            DeviceStatus::Kernel(4096),
        ))
    });
    let reads = [0, 4096, 8192, 12_288, 12_288];
    assert_eq!(
        ended,
        (
            MetadataOutcome::SlotUnreadable { slot: Slot::B },
            reads
                .map(|start| (super::super::device::Operation::Read, start))
                .to_vec()
        ),
        "two reads of a candidate that report their whole length and move no byte end the open with no write"
    );
    assert!(
        blank.borrow().iter().all(|&byte| byte == 0),
        "the media is unchanged"
    );
}

/// On a sealed area with `Committed(FORMAT)`, a cold attach over a `FORMAT` root and an `OTHER` root one generation lower reads both slots and each slot B candidate, then writes its RESET root to the `OTHER` slot first. With the two roots at one generation, or with `Pending(FORMAT)`, the attach returns `FormatMismatch` and preserves the medium.
#[test]
fn a_sealed_cold_attach_under_a_committed_label_resets_over_a_lower_root_of_another_id_behind_its_scan()
 {
    use super::super::device::{BlockWrite, Operation};
    use super::super::volume_fixture::{OneBlock, decoded_roots};
    use super::sealed_sim_tests::{CANDIDATES, place_sectored};
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let root = |generation| {
        Root::reset(
            generation,
            crate::storage::TEST_CLOCK.encode(),
            crate::storage::TEST_FEED.encode(),
        )
    };
    let pair = |stale: Slot, lower: u64| {
        let store = media(MEDIA);
        place_sectored(&store, OTHER, &root(lower), stale);
        place_sectored(&store, FORMAT, &root(below()), stale.other());
        store
    };
    for (stale, order) in [(Slot::A, [0, 4096]), (Slot::B, [4096, 0])] {
        let store = pair(stale, below() - 1);
        let (outcome, commands) = attached(&store, Labeled::Committed(FORMAT), None);
        let scanned = [0, 4096]
            .into_iter()
            .chain(CANDIDATES)
            .chain(CANDIDATES)
            .map(|start| (Operation::Read, start));
        let reset = order.map(|start| (Operation::Write, start));
        assert_eq!(
            (outcome, commands),
            (MetadataOutcome::Open, scanned.chain(reset).collect()),
            "the lower root in {stale:?}"
        );
        let written = root(crate::storage::session_at(1, 7).get());
        assert_eq!(
            decoded_roots(&store, LAYOUT),
            [Some((FORMAT, written.clone())), Some((FORMAT, written))],
            "the lower root in {stale:?}: both slots hold the session's RESET root under the label's ID"
        );
        for (label, lower) in [
            (Labeled::Committed(FORMAT), below()),
            (Labeled::Pending(FORMAT), below() - 1),
        ] {
            let store = pair(stale, lower);
            let before = store.borrow().clone();
            assert_eq!(
                opened(&store, label),
                (MetadataOutcome::FormatMismatch, 0),
                "{label:?}, the other root in {stale:?} at {lower}"
            );
            assert!(*store.borrow() == before, "{label:?}: the media unchanged");
        }
    }
}

#[path = "label_position_tests.rs"]
mod positions;

const FIRST: FormatId = FormatId([0x44; 16]);

pub(crate) fn opened_under(
    store: &super::super::device::sim::Media,
    label: Labeled,
    head: Option<Head>,
) -> (MetadataOutcome, usize) {
    let (outcome, commands) = faulted_under(store, (label, head), |_, _| None);
    let writes = (commands.iter())
        .filter(|(operation, _)| *operation == super::super::device::Operation::Write)
        .count();
    (outcome, writes)
}

pub(crate) fn arbitrary_root_area() -> super::super::device::sim::Media {
    let store = media(MEDIA);
    let mut words = crate::storage::seeded::SplitMix64::new(0x0B1A_4C0D_E5EE_D003);
    for word in store.borrow_mut()[..16_384].as_chunks_mut::<8>().0 {
        *word = words.next_u64().to_le_bytes();
    }
    store
}

#[test]
fn a_range_over_arbitrary_bytes_ends_blank_or_other_device_by_its_drive_s_head_with_no_write() {
    let head = |slots, first| Some(Head { slots, first });
    let (unrecorded, recorded) = (Labeled::Unlabeled, Labeled::Committed(FIRST));
    let foreign = HeadSlots::Roots(OTHER, None);
    let unreadable = MetadataOutcome::SlotUnreadable { slot: Slot::A };
    let committed = Labeled::Committed(FORMAT);
    let rows = [
        (committed, None, unreadable),
        (
            committed,
            head(HeadSlots::Zeros, recorded),
            MetadataOutcome::BlankDevice,
        ),
        (committed, head(HeadSlots::Zeros, unrecorded), unreadable),
        (
            committed,
            head(foreign, recorded),
            MetadataOutcome::OtherDevice,
        ),
        (committed, head(foreign, unrecorded), unreadable),
        (
            committed,
            head(HeadSlots::Roots(FIRST, None), recorded),
            unreadable,
        ),
        (committed, head(HeadSlots::Other, recorded), unreadable),
        (Labeled::Pending(FORMAT), None, MetadataOutcome::Unformatted),
        (
            Labeled::Pending(FORMAT),
            head(foreign, unrecorded),
            MetadataOutcome::OtherDevice,
        ),
        (
            Labeled::Pending(FORMAT),
            head(foreign, recorded),
            MetadataOutcome::OtherDevice,
        ),
        (
            Labeled::Pending(FORMAT),
            head(HeadSlots::Roots(FIRST, None), recorded),
            MetadataOutcome::Unformatted,
        ),
        (Labeled::Unlabeled, None, MetadataOutcome::Unformatted),
        (
            Labeled::Unlabeled,
            head(foreign, unrecorded),
            MetadataOutcome::OtherDevice,
        ),
        (
            Labeled::Unlabeled,
            head(HeadSlots::Zeros, unrecorded),
            MetadataOutcome::Unformatted,
        ),
    ];
    for (label, head, outcome) in rows {
        let store = arbitrary_root_area();
        let before = store.borrow().clone();
        assert_eq!(
            opened_under(&store, label, head),
            (outcome, 0),
            "{label:?} {head:?}"
        );
        assert!(
            *store.borrow() == before,
            "{label:?} {head:?}: the media unchanged"
        );
    }
}

#[test]
fn a_later_range_s_plan_gives_no_inputs_that_open_unformatted_over_another_drive_s_data() {
    use crate::failover::records::LabelState::{Committed, Pending};
    let foreign = HeadSlots::Roots(OTHER, None);
    for first in [None, Some(Pending), Some(Committed)] {
        for slots in [HeadSlots::Zeros, HeadSlots::Other, HeadSlots::Own, foreign] {
            let what = format!("{slots:?} under the first range's label {first:?}");
            let head = match crate::host::ranges::tests::given(slots, FIRST, first) {
                Err(refused) => {
                    let refuses = matches!(slots, HeadSlots::Zeros | HeadSlots::Other);
                    assert!(refuses, "{what}: {refused}");
                    continue;
                }
                Ok(head) => head,
            };
            for label in [Labeled::Unlabeled, Labeled::Pending(FORMAT)] {
                let store = arbitrary_root_area();
                let before = store.borrow().clone();
                assert_eq!(
                    opened_under(&store, label, head),
                    (MetadataOutcome::OtherDevice, 0),
                    "{what}: a first start under {label:?}"
                );
                assert!(*store.borrow() == before, "{what}: the media unchanged");
            }
        }
    }
}

#[test]
fn a_range_lent_by_its_own_roots_opens_under_their_id_alone() {
    use crate::failover::records::LabelState::{Committed, Pending};
    for first in [None, Some(Pending), Some(Committed)] {
        let head = crate::host::ranges::tests::given(HeadSlots::Own, FIRST, first);
        let head = head.expect("the plan's inputs over the range's own roots");
        for (label, opens) in [
            (Labeled::Committed(FORMAT), true),
            (Labeled::Committed(OTHER), false),
            (Labeled::Pending(OTHER), false),
            (Labeled::Unlabeled, false),
        ] {
            let store = rooted(FORMAT, below());
            let before = store.borrow().clone();
            let (outcome, written) = opened_under(&store, label, head);
            let what = format!("{label:?} under the first range's label {first:?}");
            if opens {
                assert_eq!(outcome, MetadataOutcome::Open, "{what}");
            } else {
                let other = (MetadataOutcome::OtherDevice, 0);
                assert_eq!((outcome, written), other, "{what}");
                assert!(*store.borrow() == before, "{what}: the media unchanged");
            }
        }
    }
}
