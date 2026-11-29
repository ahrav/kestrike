//! A reader's entry that meets a close of admission.
//!
//! The scenario registers one reader on a one-record storage, runs zero, one or two whole intervals
//! through it, and then closes admission in one of two places: inside `Registration::enter`, between
//! the pin store and the cutoff read, through the hook `register::INTERPOSE_AFTER_PIN`; or before the
//! call, through `Storage::close`. The entry must refuse `PinError::Closed`, count no interval and
//! leave the record claimed with no pinned era. A second entry must refuse `Closed` again, never
//! `Leaked`, and dropping the registration must return the record. The counterpart runs the same steps
//! with a hook that leaves admission open: the entry pins the current era and counts one interval,
//! and its exit clears the pin.
//!
//! Each case decides its facts into a `Seen`, drops its fixtures, and only then asserts.

use std::sync::atomic::{AtomicBool, Ordering};

use super::config::StorageConfig;
use super::layout::IO_UNIT;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::register::{INTERPOSE_AFTER_PIN, PinError, RegistrationIndex, RegistrationReport};
use super::test_platform::TestPlatform;

/// Whole intervals entered and exited before the entry under test.
const EARLIER_INTERVALS: [u64; 3] = [0, 1, 2];

/// Where admission closes relative to the entry under test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Close {
    /// Inside the entry, after its pin store and before its cutoff read.
    AfterPin,
    /// Before the entry is called.
    BeforeCall,
    /// Never: the hook runs at the same point and leaves the cutoff as it is.
    Never,
}

/// A storage with one registration record.
fn storage() -> Storage<TestPlatform> {
    let config = StorageConfig {
        page_size: 4096,
        engine_budget: 1 << 24,
        body_cap: 200,
        metadata_cap: Some(16),
        lease_limit: 8,
        object_rights: 8,
        reader_limit: 1,
        volume: crate::storage::test_volume(4 * IO_UNIT, 4),
    };
    Storage::initialize(
        &config
            .validate()
            .expect("premise: the storage configuration validates"),
        &PlacementConfig { control_home: 0 },
        TestPlatform::heap(4096),
    )
    .expect("premise: the storage initializes")
}

fn close(flag: &AtomicBool) {
    flag.store(true, Ordering::SeqCst);
}

fn leave_open(_flag: &AtomicBool) {}

fn report(storage: &Storage<TestPlatform>, index: RegistrationIndex) -> RegistrationReport {
    storage
        .registration_report(index)
        .expect("premise: the claimed record reports")
}

/// What one entry, and the entry after it, did to the record.
#[derive(Debug)]
struct Seen {
    /// The era the storage reported before the entry under test.
    era: u64,
    /// The entry under test: the era its guard read back, or the refusal.
    first: Result<u64, PinError>,
    /// Whether the hook ran inside the entry under test, for the cases that arm it.
    hook_ran: bool,
    /// Whether admission was closed once the entry under test returned.
    closed_after: bool,
    /// The record while the entry's guard was alive, or right after its refusal.
    during: RegistrationReport,
    /// The record after the guard of the entry under test, if any, exited.
    after_first: RegistrationReport,
    /// The entry after it.
    second: Result<u64, PinError>,
    /// The record after the second entry's guard, if any, exited.
    after_second: RegistrationReport,
    /// The record after the registration was dropped.
    returned: RegistrationReport,
}

/// Registers, runs `earlier` whole intervals, then enters twice with admission closed at `close_at`.
fn run(close_at: Close, earlier: u64) -> Seen {
    let storage = storage();
    let mut registration = storage
        .register()
        .expect("premise: the open storage admits one registration");
    let index = registration.index();
    for _ in 0..earlier {
        registration
            .enter()
            .expect("premise: an earlier interval enters on open storage")
            .exit();
    }
    let before = report(&storage, index);
    assert_eq!(
        before,
        RegistrationReport {
            claimed: true,
            pinned_era: None,
            intervals: earlier
        },
        "premise: the record is claimed, unpinned and has counted the earlier intervals"
    );
    let era = storage
        .era_report()
        .expect("premise: the live storage reports its era")
        .era;

    match close_at {
        Close::AfterPin => INTERPOSE_AFTER_PIN.with(|hook| hook.set(Some(close))),
        Close::BeforeCall => storage.close(),
        Close::Never => INTERPOSE_AFTER_PIN.with(|hook| hook.set(Some(leave_open))),
    }
    let (first, during) = match registration.enter() {
        Ok(guard) => {
            let pinned = guard.era();
            let during = report(&storage, index);
            guard.exit();
            (Ok(pinned), during)
        }
        Err(refused) => (Err(refused), report(&storage, index)),
    };
    // Taking the hook disarms one the entry did not reach, so it cannot run in the second entry.
    let hook_ran = INTERPOSE_AFTER_PIN.with(|hook| hook.take()).is_none();
    let closed_after = storage.is_closed();
    let after_first = report(&storage, index);

    let second = registration.enter().map(|guard| {
        let pinned = guard.era();
        guard.exit();
        pinned
    });
    let after_second = report(&storage, index);
    drop(registration);
    let returned = report(&storage, index);
    Seen {
        era,
        first,
        hook_ran,
        closed_after,
        during,
        after_first,
        second,
        after_second,
        returned,
    }
}

/// The refusal under test: `Closed` from both entries, no interval counted and no pin left.
fn assert_refused_closed(seen: &Seen, earlier: u64, case: &str) {
    let unpinned = RegistrationReport {
        claimed: true,
        pinned_era: None,
        intervals: earlier,
    };
    assert!(
        seen.closed_after,
        "{case}: premise: admission is closed after the entry: {seen:?}"
    );
    assert_eq!(
        seen.first,
        Err(PinError::Closed),
        "{case}: the entry whose cutoff read finds admission closed refuses Closed: {seen:?}"
    );
    assert_eq!(
        seen.during, unpinned,
        "{case}: the refused entry leaves the record claimed, unpinned and counts no interval: {seen:?}"
    );
    assert_eq!(
        seen.second,
        Err(PinError::Closed),
        "{case}: a second entry refuses Closed again, never Leaked: {seen:?}"
    );
    assert_eq!(
        seen.after_second, unpinned,
        "{case}: the second refusal leaves the record claimed, unpinned and counts no interval: {seen:?}"
    );
    assert_eq!(
        seen.after_first, unpinned,
        "{case}: the record between the two entries: {seen:?}"
    );
    assert_eq!(
        seen.returned,
        RegistrationReport {
            claimed: false,
            pinned_era: None,
            intervals: earlier
        },
        "{case}: dropping the registration returns the record unpinned: {seen:?}"
    );
}

/// A close that lands between the entry's pin store and its cutoff read clears the new pin: the
/// entry refuses `Closed`, counts nothing, and the record reports no pinned era.
#[test]
fn a_close_after_the_pin_store_refuses_closed_and_leaves_the_record_unpinned() {
    for earlier in EARLIER_INTERVALS {
        let seen = run(Close::AfterPin, earlier);
        let case = format!("close after the pin store, {earlier} earlier intervals");
        assert!(
            seen.hook_ran,
            "{case}: premise: the hook ran inside the entry: {seen:?}"
        );
        assert_refused_closed(&seen, earlier, &case);
    }
}

/// A close that landed before the entry was called is found by the same cutoff read, with the
/// same refusal and the same unpinned record.
#[test]
fn a_close_before_the_call_refuses_closed_and_leaves_the_record_unpinned() {
    for earlier in EARLIER_INTERVALS {
        let seen = run(Close::BeforeCall, earlier);
        let case = format!("close before the call, {earlier} earlier intervals");
        assert_refused_closed(&seen, earlier, &case);
    }
}

/// The counterpart: the same steps with a hook that leaves admission open. The entry pins the current
/// era and counts one interval, its exit clears the pin, and the next entry does the same.
#[test]
fn an_entry_on_open_storage_pins_the_current_era_and_its_exit_clears_the_pin() {
    for earlier in EARLIER_INTERVALS {
        let seen = run(Close::Never, earlier);
        let case = format!("admission left open, {earlier} earlier intervals");
        assert!(
            seen.hook_ran,
            "{case}: premise: the hook ran inside the entry: {seen:?}"
        );
        assert!(
            !seen.closed_after,
            "{case}: premise: admission stays open: {seen:?}"
        );
        assert_eq!(
            seen.first,
            Ok(seen.era),
            "{case}: the entry pins the current era: {seen:?}"
        );
        assert_eq!(
            seen.during,
            RegistrationReport {
                claimed: true,
                pinned_era: Some(seen.era),
                intervals: earlier + 1
            },
            "{case}: the record reports the pinned era and one more interval: {seen:?}"
        );
        assert_eq!(
            seen.after_first,
            RegistrationReport {
                claimed: true,
                pinned_era: None,
                intervals: earlier + 1
            },
            "{case}: the guard's exit clears the pin: {seen:?}"
        );
        assert_eq!(
            seen.second,
            Ok(seen.era),
            "{case}: the next entry pins again: {seen:?}"
        );
        assert_eq!(
            seen.after_second,
            RegistrationReport {
                claimed: true,
                pinned_era: None,
                intervals: earlier + 2
            },
            "{case}: the next exit clears the pin: {seen:?}"
        );
        assert_eq!(
            seen.returned,
            RegistrationReport {
                claimed: false,
                pinned_era: None,
                intervals: earlier + 2
            },
            "{case}: dropping the registration returns the record: {seen:?}"
        );
    }
}
