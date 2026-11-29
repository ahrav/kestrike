//! Dropping an owner leaves whatever it still owns mapped
//! until the process exits; only finalization unmaps.
//!
//! Each test builds a Storage on the logging heap platform, keeps the
//! platform's log handle, and compares the log before and after the drop. The
//! two scenarios drop a storage that was never finalized, one without and one
//! with an index mapping. The sibling finalizes the same two configurations
//! first and shows that finalization, and not the drop, makes the unmap calls.

use super::config::StorageConfig;
use super::finalize::{Finalization, Phase};
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::publish_tests::{index_config, storage_with};
use super::test_platform::{Call, Log, Op, TestPlatform, finalize};

const PAGE: usize = 4096;
const SLOTS: usize = 4;
/// Slots of the indexed storage: at least the index's eight visible records.
const INDEXED_SLOTS: usize = 16;

/// A storage with no index: it owns the root and the control mapping.
fn plain(platform: TestPlatform) -> Storage<TestPlatform> {
    let config = StorageConfig {
        page_size: PAGE,
        engine_budget: 1 << 20,
        body_cap: 400,
        metadata_cap: Some(64),
        lease_limit: 1024,
        object_rights: 64,
        reader_limit: 4,
        volume: crate::storage::test_volume(SLOTS * crate::storage::IO_UNIT, SLOTS),
    };
    let placement = PlacementConfig { control_home: 0 };
    Storage::initialize(&config.validate().unwrap(), &placement, platform).unwrap()
}

/// A storage with an index: it owns the root, the control and the index
/// mapping.
fn indexed(platform: TestPlatform) -> Storage<TestPlatform> {
    let limits = [8usize];
    storage_with(INDEXED_SLOTS, &index_config(&limits, (1, 1), 1), platform)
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

/// Builds a storage, finalizes it when `finalized`, then drops it and reads
/// the log the platform left behind.
fn run(build: fn(TestPlatform) -> Storage<TestPlatform>, finalized: bool) -> Seen {
    let platform = TestPlatform::heap(PAGE);
    let log: Log = platform.log();
    let mut storage = build(platform);
    let mapped = log.mapped();
    if finalized {
        assert_eq!(
            finalize(&mut storage),
            Ok(Finalization::Drained),
            "premise: an idle storage finalizes to Drained in one call"
        );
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
    let seen = run(plain, false);
    assert_drop_abandons(&seen, 2);
}

#[test]
fn dropping_a_never_finalized_indexed_storage_unmaps_nothing() {
    let seen = run(indexed, false);
    assert_drop_abandons(&seen, 3);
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
        let seen = run(build, true);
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
