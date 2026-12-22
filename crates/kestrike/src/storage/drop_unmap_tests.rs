//! Dropping an owner leaves whatever it still owns mapped
//! until the process exits; only finalization unmaps.
//!
//! Each test builds a Storage on the logging heap platform, keeps the
//! platform's log handle, and compares the log before and after the drop. The
//! two scenarios drop a storage that was never finalized, one without and one
//! with an index mapping. A third drops both configurations after a
//! finalization call that its allowance stopped behind one unmap, with the
//! phase `Finalizing` and the other mappings still owned. The sibling
//! finalizes the same two configurations to `Drained` first and shows that
//! finalization, and not the drop, makes the unmap calls.

use super::budget::WorkBudget;
use super::finalize::{Finalization, Phase, Progress};
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::publish_tests::{PAGE, index_config, storage_config, storage_with};
use super::test_platform::{Call, Log, Op, TestPlatform, finalize};

const SLOTS: usize = 4;
/// Slots of the indexed storage: at least the index's eight visible records.
const INDEXED_SLOTS: usize = 16;

/// A storage with no index: it owns the root and the control mapping.
fn plain(platform: TestPlatform) -> Storage<TestPlatform> {
    let config = storage_config(SLOTS).validate().unwrap();
    let placement = PlacementConfig { control_home: 0 };
    Storage::initialize(&config, &placement, platform).unwrap()
}

#[unit_fixture]
/// A storage with an index: it owns the root, the control and the index
/// mapping.
fn indexed(platform: TestPlatform) -> Storage<TestPlatform> {
    let limits = [8usize];
    storage_with(INDEXED_SLOTS, &index_config(&limits, (1, 1), 1), platform)
}

/// How far a run finalizes its storage before the drop.
#[derive(Debug, Clone, Copy)]
enum Finalized {
    /// No finalization call.
    Never,
    /// One call with a full allowance, which drains an idle storage.
    Drained,
    /// One call funded for the inspection of a storage of `slots` slots and
    /// for one release: it unmaps the most recent mapping and stops with
    /// `remaining` owned mappings still to walk.
    Stopped { slots: usize, remaining: usize },
}

/// What one run observed, taken from the log after the storage is gone.
#[derive(Debug)]
struct Seen {
    /// Ranges the platform mapped during initialization, in order.
    mapped: Vec<(usize, usize)>,
    /// The phase the storage was in just before the drop.
    phase: Phase,
    /// Every call logged before the drop.
    before_drop: Vec<Call>,
    /// Every call logged once the storage was dropped.
    after_drop: Vec<Call>,
    /// Ranges of the unmap calls logged once the storage was dropped.
    unmapped: Vec<(usize, usize)>,
}

/// Builds a storage, finalizes it as far as `finalized` says, then drops it
/// and reads the log the platform left behind.
fn run(build: fn(TestPlatform) -> Storage<TestPlatform>, finalized: Finalized) -> Seen {
    let platform = TestPlatform::heap(PAGE);
    let log: Log = platform.log();
    let mut storage = build(platform);
    let mapped = log.mapped();
    match finalized {
        Finalized::Never => {}
        Finalized::Drained => assert_eq!(
            finalize(&mut storage),
            Ok(Finalization::Drained),
            "premise: an idle storage finalizes to Drained in one call"
        ),
        Finalized::Stopped { slots, remaining } => {
            // The inspection visits every registration record, the credit
            // count, one gate attempt and every slot under it.
            let inspection = storage.registrations().len() + 1 + 1 + slots;
            assert_eq!(
                storage.finalize(&mut WorkBudget::new(inspection + 1)),
                Ok(Finalization::Closing(Progress {
                    released: 1,
                    retained: 0,
                    remaining,
                })),
                "premise: an allowance of the inspection and one release stops the call behind one unmap"
            );
        }
    }
    let phase = storage.phase();
    let before_drop = log.all();
    drop(storage);
    Seen {
        mapped,
        phase,
        before_drop,
        after_drop: log.all(),
        unmapped: log.ranges(Op::Unmap),
    }
}

#[unit_fixture]
/// The drop of a never-finalized owner unmaps nothing and makes no
/// other platform call.
fn assert_drop_abandons(seen: &Seen, mappings: usize) {
    assert_eq!(
        seen.mapped.len(),
        mappings,
        "premise: initialization mapped the expected regions: {seen:?}"
    );
    assert_eq!(
        seen.phase,
        Phase::Live,
        "premise: the storage was never finalized"
    );
    assert_eq!(
        seen.unmapped,
        Vec::new(),
        "dropping a never-finalized Storage unmapped a mapping it still owned"
    );
    assert_eq!(
        seen.after_drop, seen.before_drop,
        "dropping a never-finalized Storage made a platform call"
    );
}

#[test]
fn dropping_a_never_finalized_storage_unmaps_nothing() {
    let seen = run(plain, Finalized::Never);
    assert_drop_abandons(&seen, 2);
}

#[test]
fn dropping_a_never_finalized_indexed_storage_unmaps_nothing() {
    let seen = run(indexed, Finalized::Never);
    assert_drop_abandons(&seen, 3);
}

/// The drop of an owner whose finalization stopped: the call released the
/// most recent mapping and its allowance ended with the phase `Finalizing`
/// and every earlier mapping still owned. The drop makes no platform call, so
/// the log's one unmap is the stopped call's.
#[test]
fn dropping_a_storage_whose_finalization_stopped_unmaps_nothing_more() {
    for (build, slots, mappings) in [
        (plain as fn(TestPlatform) -> Storage<TestPlatform>, SLOTS, 2),
        (indexed, INDEXED_SLOTS, 3),
    ] {
        let remaining = mappings - 1;
        let seen = run(build, Finalized::Stopped { slots, remaining });
        assert_eq!(
            seen.mapped.len(),
            mappings,
            "premise: initialization mapped the expected regions: {seen:?}"
        );
        assert_eq!(
            seen.phase,
            Phase::Finalizing,
            "premise: the stopped call left the phase Finalizing: {seen:?}"
        );
        assert_eq!(
            seen.after_drop, seen.before_drop,
            "dropping a Storage whose finalization stopped made a platform call: {seen:?}"
        );
        assert_eq!(
            seen.unmapped,
            [seen.mapped[remaining]],
            "the one unmap is the stopped call's, of the most recent mapping: {seen:?}"
        );
    }
}

/// The sibling: the same two configurations finalized to Drained. Each
/// mapped range is unmapped exactly once, most recent first, by the
/// finalization, and the drop after it adds no call.
#[test]
fn only_finalization_unmaps_and_the_drop_after_it_calls_nothing() {
    for (build, mappings) in [
        (plain as fn(TestPlatform) -> Storage<TestPlatform>, 2),
        (indexed, 3),
    ] {
        let seen = run(build, Finalized::Drained);
        assert_eq!(seen.mapped.len(), mappings, "{seen:?}");
        assert_eq!(seen.phase, Phase::Drained);
        let mut expected = seen.mapped.clone();
        expected.reverse();
        assert_eq!(
            seen.unmapped, expected,
            "finalization unmaps each mapped range once, most recent first"
        );
        let unmaps_before_drop: Vec<(usize, usize)> = seen
            .before_drop
            .iter()
            .filter(|call| call.op == Op::Unmap)
            .map(|call| (call.base, call.len))
            .collect();
        assert_eq!(
            unmaps_before_drop, expected,
            "the unmap calls are the finalization's, made before the drop"
        );
        assert_eq!(
            seen.after_drop, seen.before_drop,
            "the drop after a drained finalization makes no call"
        );
    }
}
