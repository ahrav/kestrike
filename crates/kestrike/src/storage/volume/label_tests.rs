use super::super::device::sim::media;
use super::super::recovery::{FormatId, Labeled, MetadataOutcome, Root, Slot};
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
    let arena = arena();
    let storage = plain(2);
    let (disk, control) = over(store);
    let session = crate::storage::session_at(1, 7);
    let authority = crate::storage::ServingAuthority::fixture_under(session).labeled(label);
    let mut volume = attach_with(&storage, &arena, disk, authority);
    let outcome = run(&mut volume, &control);
    for _ in 0..8 {
        tick(&mut volume, &control);
    }
    if outcome != MetadataOutcome::Unformatted && outcome != MetadataOutcome::Open {
        assert!(storage.is_closed(), "{label:?}: a refusal closes admission");
    }
    (outcome, writes(&control).len())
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
