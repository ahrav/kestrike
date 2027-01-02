//! A bind of a device whose device lock another holder has.
//!
//! Every bind holds a device's lock from its ownership check through its
//! move, so of two binds naming one device, the second finds it locked,
//! recorded or on `vfio-pci` and moves nothing.
//!
//! An ENI-only bind runs over the fixture host while the ENI's host-wide
//! device lock is held. The contending bind returns `BindError::Lock` with
//! kind `WouldBlock`, its kernel saw no write and its state directory holds
//! no mappings file; once the lock is free the same bind moves the ENI to
//! `vfio-pci`. The holder is a `DeviceLock` taken in the fixture's lock
//! directory, or another owner's bind of the same ENI that has published its
//! record and is at its first driver write. The control is the same bind
//! with no holder.
//!
//! Each test computes its observations into plain values, drops its
//! fixtures, and only then asserts.

use std::cell::RefCell;
use std::fs;
use std::io::ErrorKind;
use std::rc::Rc;

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{bind_eni, new_binder, observed, untouched};
use super::fake_routes4;
use super::fixture::{ENI_BDF, FakeKernel, FakeMetadata, Fixture};
use super::lock::DeviceLock;
use super::mappings::Mappings;

/// How one bind ended, as a value that outlives the fixtures.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Bound,
    Lock(ErrorKind),
    Other(String),
}

fn ended(result: Result<Mappings, BindError>) -> Ended {
    match result {
        Ok(_) => Ended::Bound,
        Err(BindError::Lock(error)) => Ended::Lock(error.kind()),
        Err(other) => Ended::Other(format!("{other:?}")),
    }
}

/// What a bind left behind: how it ended, whether its kernel saw no write, whether its state directory
/// holds a mappings file, and the ENI's driver.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    ended: Ended,
    untouched: bool,
    recorded: bool,
    driver: Option<String>,
}

fn bind_and_look(
    fixture_host_driver: impl Fn() -> Option<String>,
    binder: &Binder<FakeKernel>,
) -> Seen {
    let ended = ended(bind_eni(binder, None, &FakeMetadata::new()));
    Seen {
        ended,
        untouched: untouched(binder),
        recorded: mappings_path(&binder.state_dir).exists(),
        driver: fixture_host_driver(),
    }
}

fn refused_with_would_block() -> Seen {
    Seen {
        ended: Ended::Lock(ErrorKind::WouldBlock),
        untouched: true,
        recorded: false,
        driver: Some("ena".to_owned()),
    }
}

fn moved_to_vfio() -> Seen {
    Seen {
        ended: Ended::Bound,
        untouched: false,
        recorded: true,
        driver: Some("vfio-pci".to_owned()),
    }
}

/// The ENI's device lock is held by a `DeviceLock` taken in the lock directory the binder uses. The bind
/// refuses with `Lock` (`WouldBlock`), writes no driver attribute and leaves no record; once the holder
/// lets go, the same bind from the same state directory moves the ENI to `vfio-pci`.
#[test]
fn a_bind_of_an_eni_whose_device_lock_is_held_refuses_with_lock_and_moves_nothing() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let driver = || observed(&fixture, ENI_BDF).0;

    let before = driver();
    let held = DeviceLock::acquire(&fixture.device_locks(), ENI_BDF);
    let holder = held.as_ref().map(|_| ()).map_err(std::io::Error::kind);
    let contended = bind_and_look(driver, &binder);
    drop(held);
    let freed = bind_and_look(driver, &binder);

    drop(binder);
    drop(fixture);
    assert_eq!(
        before.as_deref(),
        Some("ena"),
        "premise: the fixture's ENI starts on ena"
    );
    assert_eq!(
        holder,
        Ok(()),
        "premise: the test takes the ENI's device lock"
    );
    assert_eq!(
        contended,
        refused_with_would_block(),
        "a bind of a device whose lock another holder has refuses with Lock (WouldBlock), writes no driver attribute and leaves no record"
    );
    assert_eq!(
        freed,
        moved_to_vfio(),
        "once the lock is free the same bind moves the ENI"
    );
}

/// Two owners, each with its own state directory and kernel, bind the same ENI. The first bind has
/// published its record and is at its first driver write when the second owner's bind runs. The second
/// bind finds the device locked: `Lock` (`WouldBlock`), no write by its kernel, no mappings file in its
/// state directory, and the ENI still on `ena`. The first bind then completes its move. After the first
/// owner releases the ENI, the second owner's same bind moves it.
#[test]
fn a_second_owner_s_bind_during_another_bind_s_move_refuses_with_lock_and_moves_nothing() {
    let fixture = Fixture::new(4096);
    let first = new_binder(&fixture);
    let second_dir = fixture.root.join("owner-2");
    let second_dir_made = fs::create_dir_all(&second_dir).is_ok();
    let second = Rc::new(Binder {
        host: fixture.host.clone(),
        kernel: fake_routes4::kernel(&fixture.host),
        state_dir: second_dir,
    });

    // What the hook saw: the first bind's record exists, the first kernel's write count is taken by the
    // caller, and the second bind's ending.
    let during: Rc<RefCell<Option<(bool, Seen)>>> = Rc::new(RefCell::new(None));
    let (keep, contender, host) = (during.clone(), second.clone(), fixture.host.clone());
    let first_record = mappings_path(&first.state_dir);
    first.kernel.before_write.replace(Some((
        "0000:00:06.0/driver_override",
        Box::new(move || {
            let recorded = first_record.exists();
            let seen = bind_and_look(|| host.driver(ENI_BDF), &contender);
            *keep.borrow_mut() = Some((recorded, seen));
        }),
    )));
    let first_seen = bind_and_look(|| observed(&fixture, ENI_BDF).0, &first);
    let during = during.borrow_mut().take();
    let first_override_writes = first
        .kernel
        .writes
        .borrow()
        .iter()
        .position(|(path, _)| path.ends_with("0000:00:06.0/driver_override"));

    // The first owner lets the ENI go; the second owner's same bind now finds the lock free.
    let released = first.release(&[]).map_err(|error| format!("{error:?}"));
    let after_release = observed(&fixture, ENI_BDF).0;
    let second_writes_before = second.kernel.writes.borrow().len();
    let freed = bind_and_look(|| observed(&fixture, ENI_BDF).0, &second);

    drop(first);
    drop(second);
    drop(fixture);
    assert_eq!(
        ENI_BDF, "0000:00:06.0",
        "premise: the hook's pattern names the ENI"
    );
    assert!(
        second_dir_made,
        "premise: the second owner's state directory exists"
    );
    assert_eq!(
        first_override_writes,
        Some(0),
        "premise: the override write the hook waits for is the first bind's first driver write"
    );
    let Some((first_recorded, contended)) = during else {
        panic!("premise: the second bind ran at the first bind's first driver write");
    };
    assert!(
        first_recorded,
        "premise: the first bind published its record before its move"
    );
    assert_eq!(
        contended,
        refused_with_would_block(),
        "a bind of a device another bind holds between its record and its move refuses with Lock (WouldBlock), writes no driver attribute and leaves no record"
    );
    assert_eq!(
        first_seen,
        moved_to_vfio(),
        "the bind that holds the lock completes its move"
    );
    assert_eq!(
        released,
        Ok(()),
        "premise: the first owner releases the ENI"
    );
    assert_eq!(
        after_release.as_deref(),
        Some("ena"),
        "premise: release restored the ENI to ena"
    );
    assert_eq!(
        second_writes_before, 0,
        "the refused bind wrote nothing before its retry"
    );
    assert_eq!(
        freed,
        moved_to_vfio(),
        "once the lock is free the second owner's same bind moves the ENI"
    );
}

/// The control: the same ENI-only bind with no holder of the device lock passes, moves the ENI and
/// records it, and leaves the lock free for the next holder.
#[test]
fn sibling_a_bind_of_an_eni_whose_device_lock_is_free_moves_it_and_frees_the_lock() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);

    let bound = bind_and_look(|| observed(&fixture, ENI_BDF).0, &binder);
    let lock_after = super::fixture::device_acquired_once_free(&fixture.device_locks(), ENI_BDF)
        .map(drop)
        .map_err(|error| error.kind());

    drop(binder);
    drop(fixture);
    assert_eq!(
        bound,
        moved_to_vfio(),
        "a bind of an unlocked ENI moves it and records it"
    );
    assert_eq!(lock_after, Ok(()), "a returned bind holds no device lock");
}
