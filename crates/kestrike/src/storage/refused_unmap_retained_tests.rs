//! A release the kernel refuses leaves that mapping retained
//! at its original base, extent, charge and code, reported through
//! `Storage::retained`, and is never retried; the cursor moves on, so later
//! extents still release exactly once.
//!
//! Each test builds a Storage on the logging heap platform, arms at most one
//! unmap to fail with a chosen code, finalizes twice, reads the retained
//! record through `Storage::retained` after each call, drops the storage and
//! asserts last.

use super::config::StorageConfig;
use super::finalize::{Finalization, FinalizeError, Phase, Progress};
use super::mapping::{Region, RetainedMapping};
use super::os::OsCode;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::test_platform::{Call, Fail, Op, TestPlatform, finalize};

const PAGE: usize = 4096;
const SLOTS: usize = 4;

/// A storage with no index: it maps the root first and the control mapping
/// second, so finalization unmaps the control mapping first.
fn storage(platform: TestPlatform) -> Storage<TestPlatform> {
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

/// What one run observed.
#[derive(Debug)]
struct Seen {
    /// Ranges the platform mapped during initialization, in order.
    mapped: Vec<(usize, usize)>,
    /// `engine_used` before the first finalization and after the second.
    used: (usize, usize),
    /// `Storage::retained` before any finalization.
    retained_before: Vec<RetainedMapping>,
    /// The first finalization's result, the phase after it, and
    /// `Storage::retained` after it.
    first: (
        Result<Finalization, FinalizeError>,
        Phase,
        Vec<RetainedMapping>,
    ),
    /// The same three readings for the second finalization.
    second: (
        Result<Finalization, FinalizeError>,
        Phase,
        Vec<RetainedMapping>,
    ),
    /// Ranges of every unmap call, refused ones included, in order.
    unmaps: Vec<(usize, usize)>,
    /// The log after the first finalization, after the second, and after
    /// the drop.
    calls: (Vec<Call>, Vec<Call>, Vec<Call>),
}

/// Runs the history with the `ordinal`-th unmap refused with `code`, or
/// with no refusal when `refuse` is `None`.
fn run(refuse: Option<(usize, OsCode)>) -> Seen {
    let platform = TestPlatform::heap(PAGE);
    let log = platform.log();
    if let Some((ordinal, code)) = refuse {
        platform.fail_at(Fail {
            op: Op::Unmap,
            ordinal,
            code,
            region: None,
        });
    }
    let mut storage = storage(platform);
    let mapped = log.ranges(Op::Map);
    let used_before = storage.engine_used();
    let retained_before = storage.retained().collect();

    let result = finalize(&mut storage);
    let first = (result, storage.phase(), storage.retained().collect());
    let after_first = log.all();

    let result = finalize(&mut storage);
    let second = (result, storage.phase(), storage.retained().collect());
    let after_second = log.all();

    let used = (used_before, storage.engine_used());
    drop(storage);
    Seen {
        mapped,
        used,
        retained_before,
        first,
        second,
        unmaps: log.ranges(Op::Unmap),
        calls: (after_first, after_second, log.all()),
    }
}

#[unit_fixture]
/// The retained record of the mapping at `position` of the two the storage mapped,
/// refused with `code`.
fn assert_retained(seen: &Seen, position: usize, region: Region, code: OsCode) {
    assert_eq!(
        seen.mapped.len(),
        2,
        "premise: initialization mapped the root and the control mapping: {seen:?}"
    );
    assert_eq!(
        seen.retained_before,
        [],
        "premise: nothing is retained before a release is refused"
    );
    let closing = Ok(Finalization::Closing(Progress {
        released: 1,
        retained: 1,
        remaining: 0,
    }));
    assert_eq!(
        (seen.first.0, seen.first.1),
        (closing, Phase::Finalizing),
        "premise: the finalization with one refused unmap ends Closing with one retained"
    );
    let (base, len) = seen.mapped[position];
    let record = [RetainedMapping {
        region,
        base,
        len,
        code,
    }];
    assert_eq!(
        seen.first.2, record,
        "Storage::retained reports the refused mapping at its base, extent and code after finalization"
    );
    assert_eq!(
        seen.used.1, seen.used.0,
        "the retained mapping keeps its charge"
    );
    let mut expected = seen.mapped.clone();
    expected.reverse();
    assert_eq!(
        seen.unmaps, expected,
        "each release is attempted exactly once, most recent first, the refused one included"
    );
    assert_eq!(
        (seen.second.0, seen.second.1),
        (closing, Phase::Finalizing),
        "a repeated finalization reports the same progress"
    );
    assert_eq!(
        seen.second.2, record,
        "the retained record stays readable after a repeated finalization"
    );
    assert_eq!(
        seen.calls.1, seen.calls.0,
        "a repeated finalization does not retry the refused unmap"
    );
    assert_eq!(
        seen.calls.2, seen.calls.1,
        "the drop does not retry the refused unmap"
    );
}

#[test]
fn a_refused_control_unmap_is_readable_as_retained_and_never_retried() {
    let code = OsCode(16);
    let seen = run(Some((1, code)));
    assert_retained(&seen, 1, Region::Control, code);
}

#[test]
fn a_refused_root_unmap_is_readable_as_retained_and_never_retried() {
    let code = OsCode(22);
    let seen = run(Some((2, code)));
    assert_retained(&seen, 0, Region::Root, code);
}

/// The sibling: the same history with no refusal drains, and
/// `Storage::retained` is empty before and after.
#[test]
fn with_no_refusal_the_storage_drains_and_retains_nothing() {
    let seen = run(None);
    assert_eq!(seen.mapped.len(), 2, "{seen:?}");
    assert_eq!(seen.retained_before, []);
    assert_eq!(
        (seen.first.0, seen.first.1),
        (Ok(Finalization::Drained), Phase::Drained)
    );
    assert_eq!(seen.first.2, []);
    let mut expected = seen.mapped.clone();
    expected.reverse();
    assert_eq!(seen.unmaps, expected);
    assert_eq!(
        (seen.second.0, seen.second.1),
        (Err(FinalizeError::Drained), Phase::Drained)
    );
    assert_eq!(seen.second.2, []);
    assert_eq!(seen.used.1, seen.used.0);
    assert_eq!(seen.calls.1, seen.calls.0);
    assert_eq!(seen.calls.2, seen.calls.1);
}
