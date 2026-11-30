//! Entry pins the era with `grace::pin`: a `Relaxed` load that refuses unless the record's pin
//! is the inactive zero, then a `SeqCst` store of the era; entry then reads the cutoff with `SeqCst`, and a
//! close that landed first clears the new pin and refuses.
//!
//! The tests take the observable half: a close that landed before the cutoff read leaves the record unpinned
//! and the refusal is `Closed`. Two tests close admission, one between the pin store and the cutoff read
//! of `Registration::enter` (the `INTERPOSE_AFTER_PIN` hook, which also samples the record so the pin is seen
//! stored when the close lands), one before the call. Each then reads the record's report, enters again and
//! looks a key up through the same registration. The sibling runs the same entry with admission open.
//!
//! Every expected value is the test's own: the era is read from the era report before the entry, the
//! interval count is the number of entries the test saw succeed, and the refusals are the ones
//! `PinError`'s documentation names.
//!
//! The tests are about `storage::register` and reach it from `storage`.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use super::register::{INTERPOSE_AFTER_PIN, PinError};
use super::test_platform::TestPlatform;
use super::{
    LookupError, PlacementConfig, RegistrationIndex, RegistrationReport, Storage, StorageConfig,
    WorkBudget,
};

const PAGE: usize = 4096;
const SLOTS: usize = 4;

/// The key the lookups name; nothing is published under it.
const KEY: [u8; 32] = [0x5A; 32];

thread_local! {
    /// The storage and record the hook samples, set by the test that arms the hook.
    static WATCHED: Cell<Option<(&'static Storage<TestPlatform>, usize)>> = const { Cell::new(None) };

    /// The era the hook found pinned on the watched record when it closed admission: `None` until the hook
    /// ran, `Some(None)` when it ran and found the record unpinned.
    static PINNED_AT_CLOSE: Cell<Option<Option<u64>>> = const { Cell::new(None) };
}

/// A live storage with one registration record and no index.
fn storage() -> Storage<TestPlatform> {
    let config = StorageConfig {
        page_size: PAGE,
        engine_budget: 1 << 24,
        body_cap: 200,
        metadata_cap: Some(16),
        lease_limit: 8,
        object_rights: 8,
        reader_limit: 1,
        volume: crate::storage::test_volume(SLOTS * crate::storage::IO_UNIT, SLOTS),
    };
    Storage::initialize(
        &config.validate().expect("a valid configuration"),
        &PlacementConfig { control_home: 0 },
        TestPlatform::heap(PAGE),
    )
    .expect("an initialized storage")
}

fn report(storage: &Storage<TestPlatform>, index: usize) -> Option<RegistrationReport> {
    storage.registration_report(RegistrationIndex(index))
}

/// The hook: samples the watched record's pin, then closes admission.
fn sample_and_close(closed: &AtomicBool) {
    let pinned = WATCHED
        .with(Cell::get)
        .and_then(|(storage, index)| report(storage, index))
        .map(|report| report.pinned_era);
    PINNED_AT_CLOSE.with(|seen| seen.set(pinned));
    closed.store(true, Ordering::SeqCst);
}

/// When admission closes, relative to the first entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Close {
    /// Never: the sibling.
    Never,
    /// Before the call.
    BeforeEntry,
    /// Between the entry's pin store and its cutoff read.
    AfterPin,
}

/// What one test saw.
#[derive(Debug)]
struct Seen {
    /// Premise: the era the next pin would hold, read before the first entry.
    era: Option<u64>,
    /// Premise: the record before the first entry.
    before: Option<RegistrationReport>,
    /// Premise: whether admission read closed before the first entry.
    closed_before: bool,
    /// The era the hook found pinned when it closed admission; `None` when no hook ran.
    pinned_at_close: Option<Option<u64>>,
    /// Whether the hook was still armed after the first entry.
    hook_left: bool,
    /// The first entry: the era its guard read back, or its refusal.
    first: Result<u64, PinError>,
    /// The record while the first entry's outcome was in hand: under the guard when it succeeded.
    during: Option<RegistrationReport>,
    /// The record after the first entry ended.
    after: Option<RegistrationReport>,
    /// Whether admission read closed after the first entry.
    closed_after: bool,
    /// The second entry, as the first.
    second: Result<u64, PinError>,
    /// The record after the second entry ended.
    after_second: Option<RegistrationReport>,
    /// A lookup through the same registration: its refusal, or `None` for a lease.
    lookup: Option<LookupError>,
    /// The record after the lookup.
    after_lookup: Option<RegistrationReport>,
}

/// Registers on a fresh storage, closes admission as `close` says, enters twice and looks [`KEY`] up. The
/// verdict is taken into a value and the registration dropped before anything is asserted. The storage is
/// leaked, so the hook can hold it and no fixture destructor runs after a failed check.
fn run(close: Close) -> Seen {
    let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(storage()));
    let mut registration = storage.register().expect("premise: a registration");
    let index = registration.index().0;
    let era = storage.era_report().map(|eras| eras.era);
    let before = report(storage, index);
    PINNED_AT_CLOSE.with(|seen| seen.set(None));
    match close {
        Close::Never => {}
        Close::BeforeEntry => storage.close(),
        Close::AfterPin => {
            WATCHED.with(|watched| watched.set(Some((storage, index))));
            INTERPOSE_AFTER_PIN.with(|hook| hook.set(Some(sample_and_close)));
        }
    }
    let closed_before = storage.is_closed();
    let (first, during) = match registration.enter() {
        Ok(guard) => (Ok(guard.era()), report(storage, index)),
        Err(refused) => (Err(refused), report(storage, index)),
    };
    let hook_left = INTERPOSE_AFTER_PIN.with(|hook| hook.take().is_some());
    WATCHED.with(|watched| watched.set(None));
    let after = report(storage, index);
    let closed_after = storage.is_closed();
    let second = registration.enter().map(|guard| guard.era());
    let after_second = report(storage, index);
    let lookup = registration
        .lookup(&KEY, 3, &mut WorkBudget::new(1024))
        .err();
    let after_lookup = report(storage, index);
    drop(registration);
    Seen {
        era,
        before,
        closed_before,
        pinned_at_close: PINNED_AT_CLOSE.with(Cell::take),
        hook_left,
        first,
        during,
        after,
        closed_after,
        second,
        after_second,
        lookup,
        after_lookup,
    }
}

/// The record of a claimed registration with no interval in progress and `intervals` entered.
fn unpinned(intervals: u64) -> Option<RegistrationReport> {
    Some(RegistrationReport {
        claimed: true,
        pinned_era: None,
        intervals,
    })
}

/// Premises of every test: a live storage whose era report names an era, and a claimed record that
/// holds no pin and has counted no interval before the first entry.
fn premises(seen: &Seen) {
    assert!(
        seen.era.is_some_and(|era| era != 0) && seen.before == unpinned(0),
        "premise: a live era and an unpinned, uncounted record before the entry: {seen:?}"
    );
}

/// An entry whose cutoff read found admission closed: the refusal is `Closed`, the pin
/// the entry stored is cleared again and no interval is counted; a later entry on the same record refuses
/// `Closed` again, where a pin left behind would refuse `Leaked`, and a lookup through the registration
/// reports `Closed`.
fn refused_closed_and_unpinned(seen: &Seen) {
    assert_eq!(
        (seen.first, seen.during, seen.after),
        (Err(PinError::Closed), unpinned(0), unpinned(0)),
        "a close that landed first clears the new pin and refuses: {seen:?}"
    );
    assert_eq!(
        (seen.second, seen.after_second),
        (Err(PinError::Closed), unpinned(0)),
        "the record holds no pin, so the next entry refuses Closed, not Leaked: {seen:?}"
    );
    assert_eq!(
        (seen.lookup, seen.after_lookup),
        (Some(LookupError::Closed), unpinned(0)),
        "a lookup through the registration reports Closed and pins nothing: {seen:?}"
    );
}

/// Admission closes after the entry stored its pin and before its cutoff read.
#[test]
fn a_close_between_the_pin_store_and_the_cutoff_read_clears_the_pin_and_refuses_closed() {
    let seen = run(Close::AfterPin);
    premises(&seen);
    assert!(
        !seen.closed_before && !seen.hook_left && seen.closed_after,
        "premise: admission was open at the call and the hook closed it: {seen:?}"
    );
    assert_eq!(
        seen.pinned_at_close,
        Some(seen.era),
        "premise: the close landed with the entry's pin stored at the current era: {seen:?}"
    );
    refused_closed_and_unpinned(&seen);
}

/// Admission closed before the call: the entry still stores its pin first, then reads the cutoff.
#[test]
fn a_close_before_the_entry_clears_the_pin_and_refuses_closed() {
    let seen = run(Close::BeforeEntry);
    premises(&seen);
    assert!(
        seen.closed_before && seen.closed_after && seen.pinned_at_close.is_none(),
        "premise: admission was closed before the call and no hook ran: {seen:?}"
    );
    refused_closed_and_unpinned(&seen);
}

/// The sibling: the same steps with admission open. Each entry pins the current era for as long as its guard
/// lives and counts one interval, and the lookup, which finds nothing under the key of a storage without
/// an index, is not refused `Closed`.
#[test]
fn an_entry_with_admission_open_pins_the_era_until_its_guard_ends() {
    let seen = run(Close::Never);
    premises(&seen);
    assert!(
        !seen.closed_before && !seen.closed_after && seen.pinned_at_close.is_none(),
        "premise: admission stayed open and no hook ran: {seen:?}"
    );
    let era = seen.era.expect("checked by the premises");
    let pinned = Some(RegistrationReport {
        claimed: true,
        pinned_era: Some(era),
        intervals: 1,
    });
    assert_eq!(
        (seen.first, seen.during, seen.after),
        (Ok(era), pinned, unpinned(1)),
        "an open entry pins the era and its guard's end clears the pin: {seen:?}"
    );
    assert_eq!(
        (seen.second, seen.after_second),
        (Ok(era), unpinned(2)),
        "the record is inactive again, so the next entry pins: {seen:?}"
    );
    assert!(
        seen.lookup
            .is_some_and(|refusal| refusal != LookupError::Closed)
            && seen
                .after_lookup
                .is_some_and(|report| report.pinned_era.is_none()),
        "the open lookup is not refused Closed and leaves no pin: {seen:?}"
    );
}
