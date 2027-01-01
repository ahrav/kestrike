//! Failures in a record's removal.
//!
//! A record's removal unlinks the file, then opens and syncs its directory.
//! An unlink that fails returns its error with the file in place. A directory
//! open or sync that fails returns its error too, with the file already gone:
//! the caller learns that the removal may not be durable. `Binder::release`
//! reports either as its `mappings` step.
//!
//! Each test computes what it saw into plain values, lets its fixture go, and
//! asserts last.

use std::fs;

use super::binder::{BindError, mappings_path};
use super::binder_tests::{bind_eni, new_binder, observed};
use super::fixture::{ENI_BDF, FakeMetadata, Fixture};
use super::mappings::Mappings;
use super::record_step::{RecordStep, SCRIPT, Script, Scripted};

/// The steps one scripted run reached, each with the outcome it took.
type Reached = Vec<(RecordStep, Option<Scripted>)>;

/// Runs `body` with `fault` scripted on this thread and returns its result,
/// the steps it reached, and how many scripted outcomes it left unconsumed.
fn scripted<T>(fault: Option<(RecordStep, i32)>, body: impl FnOnce() -> T) -> (T, Reached, usize) {
    SCRIPT.set(Some(Script {
        outcomes: fault
            .map(|(step, errno)| (step, Scripted::Errno(errno)))
            .into_iter()
            .collect(),
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let result = body();
    let script = SCRIPT.take().expect("the script stays installed");
    (result, script.reached, script.outcomes.len())
}

/// How a release ended.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Ok,
    /// `BindError::Step` named `mappings`: its errno, and the address and
    /// driver of the device state it carries.
    Mappings {
        errno: Option<i32>,
        bdf: String,
        driver: Option<String>,
    },
    Other(String),
}

/// What one release of an ENI-only bind showed.
#[derive(Debug, PartialEq, Eq)]
struct Released {
    /// The bind succeeded, published its record and moved the ENI off `ena`.
    bound: bool,
    ended: Ended,
    record_present: bool,
    /// The ENI's driver and override after the release.
    eni: (Option<String>, Option<String>),
    reached: Reached,
    unconsumed: usize,
}

/// Binds the fixture's ENI alone, then releases it with `fault` scripted for
/// the release only: the bind's own record write reaches the directory steps
/// too, so the script goes in after it.
fn release_with(fault: Option<(RecordStep, i32)>) -> Released {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let path = mappings_path(&fixture.state_dir());
    let bind = bind_eni(&binder, None, &FakeMetadata::new());
    let bound =
        bind.is_ok() && path.exists() && observed(&fixture, ENI_BDF).0.as_deref() != Some("ena");
    let (released, reached, unconsumed) = scripted(fault, || binder.release(&[]));
    let ended = match released {
        Ok(()) => Ended::Ok,
        Err(BindError::Step {
            step: "mappings",
            error,
            state,
        }) => Ended::Mappings {
            errno: error.and_then(|error| error.raw_os_error()),
            bdf: state.bdf,
            driver: state.driver,
        },
        Err(other) => Ended::Other(format!("{other:?}")),
    };
    let seen = Released {
        bound,
        ended,
        record_present: path.exists(),
        eni: observed(&fixture, ENI_BDF),
        reached,
        unconsumed,
    };
    drop(binder);
    drop(fixture);
    seen
}

/// A release whose record removal fails at `at` with `errno` after the
/// unlink: the error comes back as the `mappings` step with that errno, the
/// ENI is back on `ena`, and the record is gone.
fn directory_failure_is_returned(
    at: RecordStep,
    errno: i32,
    reached: &[(RecordStep, Option<Scripted>)],
) {
    let seen = release_with(Some((at, errno)));
    assert!(
        seen.bound,
        "premise: the ENI-only bind published a record and moved the ENI"
    );
    assert_eq!(seen.unconsumed, 0, "premise: the release reached {at:?}");
    assert_eq!(
        seen.reached, reached,
        "premise: the unlink made its call before {at:?} failed"
    );
    assert_eq!(
        seen.ended,
        Ended::Mappings {
            errno: Some(errno),
            bdf: ENI_BDF.into(),
            driver: Some("ena".into()),
        },
        "a {at:?} failure after the unlink is the release's `mappings` error"
    );
    assert_eq!(seen.eni, (Some("ena".into()), None), "the ENI is restored");
    assert!(!seen.record_present, "the record is already removed");
}

#[test]
fn release_returns_a_directory_open_failure_after_the_unlink() {
    directory_failure_is_returned(
        RecordStep::DirectoryOpen,
        libc::EMFILE,
        &[
            (RecordStep::Rename, None),
            (RecordStep::Probe, None),
            (RecordStep::Unlink, None),
            (
                RecordStep::DirectoryOpen,
                Some(Scripted::Errno(libc::EMFILE)),
            ),
        ],
    );
}

#[test]
fn release_returns_a_directory_sync_failure_after_the_unlink() {
    directory_failure_is_returned(
        RecordStep::DirectorySync,
        libc::EIO,
        &[
            (RecordStep::Rename, None),
            (RecordStep::Probe, None),
            (RecordStep::Unlink, None),
            (RecordStep::DirectoryOpen, None),
            (RecordStep::DirectorySync, Some(Scripted::Errno(libc::EIO))),
        ],
    );
}

/// Discards an existing file under a fixture's state directory with `fault`
/// scripted, and returns whether the file existed before, the errno of the
/// result (`Ok(None)` for success), whether the file exists after, and how
/// many scripted outcomes were left.
fn discard_with(fault: Option<(RecordStep, i32)>) -> (bool, Result<(), Option<i32>>, bool, usize) {
    let fixture = Fixture::new(4096);
    let path = fixture.state_dir().join("record");
    let written = fs::create_dir_all(fixture.state_dir())
        .and_then(|()| fs::write(&path, b"format=1\n"))
        .is_ok()
        && path.exists();
    let (discarded, _, unconsumed) = scripted(fault, || Mappings::discard(&path));
    let present = path.exists();
    drop(fixture);
    (
        written,
        discarded.map_err(|error| error.raw_os_error()),
        present,
        unconsumed,
    )
}

/// An `ErrnoOn` fails the sync of the directory it names. A removal in
/// another directory consumes the `ErrnoOn` and records `Pass` for
/// `DirectorySync`.
#[test]
fn a_sync_failure_scripted_for_one_directory_passes_a_removal_in_another() {
    use std::os::unix::fs::MetadataExt;
    let fixture = Fixture::new(4096);
    let named = fixture.state_dir();
    let other = named.join("other");
    let records = [other.join("record"), named.join("record")];
    let written = fs::create_dir_all(&other).is_ok()
        && (records.iter()).all(|path| fs::write(path, b"format=1\n").is_ok());
    let meta = fs::metadata(&named).unwrap();
    let on_named = Scripted::ErrnoOn {
        errno: libc::EIO,
        device: meta.dev(),
        inode: meta.ino(),
    };
    SCRIPT.set(Some(Script {
        outcomes: vec![(RecordStep::DirectorySync, on_named); 2],
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let discarded = (records.each_ref())
        .map(|path| Mappings::discard(path).map_err(|error| error.raw_os_error()));
    let script = SCRIPT.take().expect("the script stays installed");
    let present = records.map(|path| path.exists());
    drop(fixture);
    assert!(written, "premise: both files exist before their discards");
    assert_eq!(
        discarded,
        [Ok(()), Err(Some(libc::EIO))],
        "the removal in the named directory returns the scripted errno, and the other succeeds"
    );
    let removal = |synced: Scripted| {
        [
            (RecordStep::Unlink, None),
            (RecordStep::DirectoryOpen, None),
            (RecordStep::DirectorySync, Some(synced)),
        ]
    };
    assert_eq!(
        script.reached,
        [removal(Scripted::Pass), removal(on_named)].concat(),
        "the sync of the other directory stands as `Pass`, the named directory's as the `ErrnoOn`"
    );
    assert_eq!(script.outcomes.len(), 0, "each sync consumed one outcome");
    assert_eq!(present, [false, false], "both files are unlinked");
}

/// `Mappings::discard` returns the directory's open or sync error, and the
/// file it names is gone by then.
#[test]
fn discard_returns_a_directory_failure_with_the_file_gone() {
    let seen = [
        (RecordStep::DirectoryOpen, libc::EMFILE),
        (RecordStep::DirectorySync, libc::EIO),
    ]
    .map(|(at, errno)| (at, errno, discard_with(Some((at, errno)))));
    for (at, errno, (written, discarded, present, unconsumed)) in seen {
        assert!(written, "premise: the file exists before the discard");
        assert_eq!(unconsumed, 0, "premise: the discard reached {at:?}");
        assert_eq!(
            discarded,
            Err(Some(errno)),
            "a {at:?} failure after the unlink is the discard's error"
        );
        assert!(!present, "the file is gone when {at:?} fails");
    }
}

/// A refused unlink returns its error and leaves the file in place: from
/// `Mappings::discard`, and from a release, which has restored the ENI by
/// then and reaches no directory step.
#[test]
fn a_refused_unlink_returns_its_error_with_the_file_in_place() {
    let fault = (RecordStep::Unlink, libc::EACCES);
    let discarded = discard_with(Some(fault));
    let released = release_with(Some(fault));
    assert_eq!(
        discarded,
        (true, Err(Some(libc::EACCES)), true, 0),
        "the discard returns the unlink's error and keeps the file"
    );
    assert!(
        released.bound,
        "premise: the ENI-only bind published a record and moved the ENI"
    );
    assert_eq!(
        released.unconsumed, 0,
        "premise: the release reached its unlink"
    );
    assert_eq!(
        released.reached,
        [
            (RecordStep::Rename, None),
            (RecordStep::Probe, None),
            (RecordStep::Unlink, Some(Scripted::Errno(libc::EACCES))),
        ],
        "a refused unlink ends the removal"
    );
    assert_eq!(
        released.ended,
        Ended::Mappings {
            errno: Some(libc::EACCES),
            bdf: ENI_BDF.into(),
            driver: Some("ena".into()),
        },
        "the refused unlink is the release's `mappings` error"
    );
    assert_eq!(
        released.eni,
        (Some("ena".into()), None),
        "the ENI is restored"
    );
    assert!(released.record_present, "the record stays in place");
}

/// The same bind and release with no fault: the release succeeds, restores
/// the ENI and removes the record through all three steps, and a discard
/// with no fault removes its file.
#[test]
fn a_release_with_no_fault_returns_ok_and_removes_the_record() {
    let released = release_with(None);
    let discarded = discard_with(None);
    assert!(
        released.bound,
        "premise: the ENI-only bind published a record and moved the ENI"
    );
    assert_eq!(
        released.ended,
        Ended::Ok,
        "a release with no fault succeeds"
    );
    assert_eq!(
        released.reached,
        [
            (RecordStep::Rename, None),
            (RecordStep::Probe, None),
            (RecordStep::Unlink, None),
            (RecordStep::DirectoryOpen, None),
            (RecordStep::DirectorySync, None),
        ],
        "the removal moves the record, looks at it and unlinks it, then opens and syncs the directory"
    );
    assert_eq!(
        released.eni,
        (Some("ena".into()), None),
        "the ENI is restored"
    );
    assert!(!released.record_present, "the record is removed");
    assert_eq!(
        discarded,
        (true, Ok(()), false, 0),
        "a discard with no fault removes its file"
    );
}
