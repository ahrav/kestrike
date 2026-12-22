//! Entry pins the era with `grace::pin`: a `Relaxed` load that refuses unless the record's pin
//! is the inactive zero, then a `SeqCst` store of the era; entry then reads the cutoff with `SeqCst`, and a
//! close that landed first clears the new pin and refuses.
//!
//! The tests take the observable half: a close that landed before the cutoff read leaves the record unpinned
//! and the refusal is `Closed`. Two tests close admission, one between the pin store and the cutoff read
//! of `Registration::enter` (the `INTERPOSE_AFTER_PIN` hook, which also samples the record so the pin is seen
//! stored when the close lands), one before the call. Each then reads the record's report, enters again,
//! looks a key up through the same registration, drops the registration and reads the record it returned.
//! The sibling runs the same entry with admission open, once with no hook and once with a hook that samples
//! the record and leaves admission open. Every test runs after zero, one and two whole intervals of the same
//! registration, so a refusal is seen to leave the count those intervals reached.
//!
//! Every expected value but one is the test's own: the era is read from the era report before the entry, the
//! interval count is the number of entries the test saw succeed, and the refusals are the ones
//! `PinError`'s documentation names. The exception is the record a drop returns after an open lookup: that
//! lookup pins an interval of its own, so the returned record is compared with the record read right after
//! the lookup, unclaimed.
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

/// Whole intervals entered and exited before the first entry.
const EARLIER_INTERVALS: [u64; 3] = [0, 1, 2];

thread_local! {
    /// The storage and record the hook samples, set by the test that arms the hook.
    static WATCHED: Cell<Option<(&'static Storage<TestPlatform>, usize)>> = const { Cell::new(None) };

    /// The era the hook found pinned on the watched record when it ran: `None` until the hook ran,
    /// `Some(None)` when it ran and found the record unpinned.
    static PINNED_IN_HOOK: Cell<Option<Option<u64>>> = const { Cell::new(None) };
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

/// Samples the watched record's pin into [`PINNED_IN_HOOK`].
fn sample() {
    let pinned = WATCHED
        .with(Cell::get)
        .and_then(|(storage, index)| report(storage, index))
        .map(|report| report.pinned_era);
    PINNED_IN_HOOK.with(|seen| seen.set(pinned));
}

/// The hook that closes: samples the watched record's pin, then closes admission.
fn sample_and_close(closed: &AtomicBool) {
    sample();
    closed.store(true, Ordering::SeqCst);
}

/// The hook that leaves admission open: samples the watched record's pin and leaves the cutoff as it is.
fn sample_and_leave_open(_closed: &AtomicBool) {
    sample();
}

/// When admission closes, relative to the first entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Close {
    /// Never, and no hook is armed.
    Never,
    /// Never: a hook runs between the entry's pin store and its cutoff read and leaves admission open.
    NeverUnderHook,
    /// Before the call.
    BeforeEntry,
    /// Between the entry's pin store and its cutoff read.
    AfterPin,
}

/// What one test saw.
#[derive(Debug)]
struct Seen {
    /// When admission closed.
    close: Close,
    /// Whole intervals entered and exited before the first entry.
    earlier: u64,
    /// Premise: the era the next pin would hold, read before the first entry.
    era: Option<u64>,
    /// Premise: the record before the first entry.
    before: Option<RegistrationReport>,
    /// Premise: whether admission read closed before the first entry.
    closed_before: bool,
    /// The era the hook found pinned when it ran; `None` when no hook ran.
    pinned_in_hook: Option<Option<u64>>,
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
    /// The record after the registration was dropped.
    returned: Option<RegistrationReport>,
}

/// Registers on a fresh storage, runs `earlier` whole intervals, closes admission as `close` says, enters
/// twice, looks [`KEY`] up and drops the registration. The verdict is taken into a value before anything is
/// asserted. The storage is leaked, so the hook can hold it and no fixture destructor runs after a failed
/// check.
fn run(close: Close, earlier: u64) -> Seen {
    let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(storage()));
    let mut registration = storage.register().expect("premise: a registration");
    let index = registration.index().0;
    for _ in 0..earlier {
        registration
            .enter()
            .expect("premise: an earlier interval enters on open storage")
            .exit();
    }
    let era = storage.era_report().map(|eras| eras.era);
    let before = report(storage, index);
    PINNED_IN_HOOK.with(|seen| seen.set(None));
    let hook: Option<fn(&AtomicBool)> = match close {
        Close::Never => None,
        Close::NeverUnderHook => Some(sample_and_leave_open),
        Close::BeforeEntry => {
            storage.close();
            None
        }
        Close::AfterPin => Some(sample_and_close),
    };
    if let Some(hook) = hook {
        WATCHED.with(|watched| watched.set(Some((storage, index))));
        INTERPOSE_AFTER_PIN.with(|armed| armed.set(Some(hook)));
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
    let returned = report(storage, index);
    Seen {
        close,
        earlier,
        era,
        before,
        closed_before,
        pinned_in_hook: PINNED_IN_HOOK.with(Cell::take),
        hook_left,
        first,
        during,
        after,
        closed_after,
        second,
        after_second,
        lookup,
        after_lookup,
        returned,
    }
}

#[unit_fixture]
/// The record of a claimed registration with no interval in progress and `intervals` entered.
fn unpinned(intervals: u64) -> Option<RegistrationReport> {
    Some(RegistrationReport {
        claimed: true,
        pinned_era: None,
        intervals,
    })
}

#[unit_fixture]
/// Premises of every test: a live storage whose era report names an era, and a claimed record that
/// holds no pin and has counted the earlier intervals before the first entry.
fn premises(seen: &Seen) {
    assert!(
        seen.era.is_some_and(|era| era != 0) && seen.before == unpinned(seen.earlier),
        "premise: a live era and an unpinned record that counted the earlier intervals before the entry: {seen:?}"
    );
}

#[unit_fixture]
/// An entry whose cutoff read found admission closed: the refusal is `Closed`, the pin
/// the entry stored is cleared again and no interval is counted; a later entry on the same record refuses
/// `Closed` again, where a pin left behind would refuse `Leaked`, a lookup through the registration
/// reports `Closed`, and dropping the registration returns the record unpinned with the count the earlier
/// intervals reached.
fn refused_closed_and_unpinned(seen: &Seen) {
    let counted = unpinned(seen.earlier);
    assert_eq!(
        (seen.first, seen.during, seen.after),
        (Err(PinError::Closed), counted, counted),
        "a close that landed first clears the new pin and refuses: {seen:?}"
    );
    assert_eq!(
        (seen.second, seen.after_second),
        (Err(PinError::Closed), counted),
        "the record holds no pin, so the next entry refuses Closed, not Leaked: {seen:?}"
    );
    assert_eq!(
        (seen.lookup, seen.after_lookup),
        (Some(LookupError::Closed), counted),
        "a lookup through the registration reports Closed and pins nothing: {seen:?}"
    );
    assert_eq!(
        seen.returned,
        Some(RegistrationReport {
            claimed: false,
            pinned_era: None,
            intervals: seen.earlier,
        }),
        "dropping the registration returns the record unpinned, with the count it had: {seen:?}"
    );
}

/// Admission closes after the entry stored its pin and before its cutoff read.
#[test]
fn a_close_between_the_pin_store_and_the_cutoff_read_clears_the_pin_and_refuses_closed() {
    for earlier in EARLIER_INTERVALS {
        let seen = run(Close::AfterPin, earlier);
        premises(&seen);
        assert!(
            !seen.closed_before && !seen.hook_left && seen.closed_after,
            "premise: admission was open at the call and the hook closed it: {seen:?}"
        );
        assert_eq!(
            seen.pinned_in_hook,
            Some(seen.era),
            "premise: the close landed with the entry's pin stored at the current era: {seen:?}"
        );
        refused_closed_and_unpinned(&seen);
    }
}

/// Admission closed before the call: the entry still stores its pin first, then reads the cutoff.
#[test]
fn a_close_before_the_entry_clears_the_pin_and_refuses_closed() {
    for earlier in EARLIER_INTERVALS {
        let seen = run(Close::BeforeEntry, earlier);
        premises(&seen);
        assert!(
            seen.closed_before && seen.closed_after && seen.pinned_in_hook.is_none(),
            "premise: admission was closed before the call and no hook ran: {seen:?}"
        );
        refused_closed_and_unpinned(&seen);
    }
}

/// The sibling: the same steps with admission open, with no hook and with a hook that runs between the pin
/// store and the cutoff read and leaves admission open. Each entry pins the current era for as long as its
/// guard lives and counts one interval, the lookup, which finds nothing under the key of a storage without
/// an index, is not refused `Closed`, and the drop returns the record unclaimed, else as the lookup left it.
#[test]
fn an_entry_with_admission_open_pins_the_era_until_its_guard_ends() {
    for (close, earlier) in [Close::Never, Close::NeverUnderHook]
        .into_iter()
        .flat_map(|close| EARLIER_INTERVALS.map(|earlier| (close, earlier)))
    {
        let seen = run(close, earlier);
        premises(&seen);
        let era = seen.era.expect("checked by the premises");
        let sampled = (seen.close == Close::NeverUnderHook).then_some(Some(era));
        assert!(
            !seen.closed_before && !seen.closed_after,
            "premise: admission stayed open: {seen:?}"
        );
        assert_eq!(
            (seen.hook_left, seen.pinned_in_hook),
            (false, sampled),
            "premise: no hook stayed armed, and one that was armed ran under the entry's pin: {seen:?}"
        );
        let pinned = Some(RegistrationReport {
            claimed: true,
            pinned_era: Some(era),
            intervals: earlier + 1,
        });
        assert_eq!(
            (seen.first, seen.during, seen.after),
            (Ok(era), pinned, unpinned(earlier + 1)),
            "an open entry pins the era and its guard's end clears the pin: {seen:?}"
        );
        assert_eq!(
            (seen.second, seen.after_second),
            (Ok(era), unpinned(earlier + 2)),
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
        assert_eq!(
            seen.returned,
            seen.after_lookup.map(|record| RegistrationReport {
                claimed: false,
                ..record
            }),
            "dropping the registration returns the record, otherwise as the lookup left it: {seen:?}"
        );
    }
}
