//! `Volume::release_driver` consumes the volume once `close` reports `Quiesced`, dropping the
//! table and handing back the driver; otherwise it returns the volume with the progress, and so
//! does `release`.
//!
//! A volume holds one read command and one write command whose completions the simulated device
//! withholds. While the device's quiesce is unproven, and while it only drains,
//! `release_driver` and `release` return the volume with a progress that is not `Quiesced`, and
//! the volume still counts both commands. Once the device proves its stop the same call returns
//! the `Quiesced` proof and the driver. The same read and write with no completion withheld are
//! released at once.

use super::super::device::sim::{QuiesceMode, SimControl};
use super::super::device::{PoolKind, QuiesceProgress, Quiesced, Released};
use super::lifecycle_tests::step;
use super::volume_tests::{
    CHUNK, SESSION, TICK, TestVolume, arena, attach, last_submitted, place, record, storage, write,
    write_set,
};
use super::{ReadOp, WriteSet};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{BufferArena, ExtentReservation, Storage};

const RELEASE_RULE: &str = "release_driver consumes the volume once close reports Quiesced; otherwise returns it with the progress";

/// What the volume counts for its commands: the table's pending commands, the live reads and the
/// write set's outstanding commands.
fn counts(volume: &TestVolume<'_, '_>, set: WriteSet) -> (usize, usize, Option<u32>) {
    (
        volume.table_report().pending as usize,
        volume.reads.live() as usize,
        volume.write_outstanding(set),
    )
}

/// A volume with one read of a placed record and one write of a new write set, each with one
/// command submitted; with `withheld` the device holds both completions.
fn loaded<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    withheld: bool,
) -> (
    TestVolume<'s, 'a>,
    SimControl,
    ReadOp,
    WriteSet,
    ExtentReservation<'s, TestPlatform>,
) {
    let (mut volume, control) = attach(storage, arena, TICK);
    let placed = record(0, 0, CHUNK, SESSION, 1);
    place(storage, &control, &placed);
    let op = volume.read_raw(&placed.read, u64::MAX).expect("admitted");
    let read = last_submitted(&control);
    let (reservation, set) = write_set(storage, &mut volume, 1);
    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    write(&mut volume, set, buffer, 0).expect("submitted");
    let written = last_submitted(&control);
    assert_ne!(read, written, "the read and the write are two commands");
    if withheld {
        control.hold(read);
        control.hold(written);
    }
    assert_eq!(
        counts(&volume, set),
        (2, 1, Some(1)),
        "both commands are out"
    );
    (volume, control, op, set, reservation)
}

/// The volume and the progress a refused release returns; a release that succeeded fails the test.
fn refused<'s, 'a, T>(
    released: Result<T, Box<(TestVolume<'s, 'a>, QuiesceProgress)>>,
    call: &str,
    unproven: bool,
) -> (TestVolume<'s, 'a>, QuiesceProgress) {
    match released {
        Ok(_) => panic!(
            "{RELEASE_RULE}: {call} released the volume before the quiesce was proven, unproven {unproven}"
        ),
        Err(refused) => *refused,
    }
}

#[test]
fn a_release_before_the_proven_quiesce_returns_the_volume_with_its_progress_and_its_commands() {
    for unproven in [true, false] {
        let storage = storage(2);
        let arena = arena();
        let (mut volume, control, op, set, reservation) = loaded(&storage, &arena, true);
        if unproven {
            control.set_quiesce(QuiesceMode::Unproven);
        }
        // The completions stay withheld through the device's ticks.
        let mut out = Vec::with_capacity(8);
        for _ in 0..4 {
            step(&mut volume, &control, 0, &mut out);
        }
        assert!(out.is_empty(), "no read event arrived");
        assert_eq!(counts(&volume, set), (2, 1, Some(1)));

        let (returned, progress) = refused(volume.release_driver(), "release_driver", unproven);
        volume = returned;
        // Neither device proves anything, so both report the two commands still out.
        assert_eq!(
            progress,
            QuiesceProgress::Draining { outstanding: 2 },
            "{RELEASE_RULE}: unproven {unproven}"
        );
        assert_eq!(
            counts(&volume, set),
            (2, 1, Some(1)),
            "{RELEASE_RULE}: the returned volume still counts its commands, unproven {unproven}"
        );
        assert!(!volume.read_drained(op), "the read keeps its record");

        let (returned, again) = refused(volume.release(), "release", unproven);
        volume = returned;
        assert!(
            !matches!(again, QuiesceProgress::Quiesced(_)),
            "{RELEASE_RULE}: {again:?}"
        );
        assert_eq!(counts(&volume, set), (2, 1, Some(1)), "{RELEASE_RULE}");

        // The device proves its stop: the same call hands back the proof and the driver.
        control.set_quiesce(QuiesceMode::Reset);
        let Ok((proof, driver)) = volume.release_driver() else {
            panic!(
                "{RELEASE_RULE}: the proven stop did not release the volume, unproven {unproven}"
            );
        };
        assert_eq!(proof, Quiesced::DeviceStopped, "{RELEASE_RULE}");
        drop((driver, out, reservation));
        assert_eq!(
            arena.release().map_err(|_| ()),
            Ok(Released::Complete),
            "every buffer came back once the volume was released"
        );
    }
}

#[test]
fn a_volume_whose_commands_all_returned_is_released_with_the_proof_and_the_driver() {
    let storage = storage(2);
    let arena = arena();
    let (mut volume, control, op, set, reservation) = loaded(&storage, &arena, false);
    let mut out = Vec::with_capacity(8);
    for _ in 0..16 {
        step(&mut volume, &control, 0, &mut out);
    }
    assert!(volume.read_drained(op), "the read ended and drained");
    assert_eq!(counts(&volume, set), (0, 0, Some(0)));
    assert_eq!(
        storage.readiness.state(),
        crate::storage::Readiness::Live,
        "premise: the volume serves ahead of its first release"
    );
    let Ok((proof, driver)) = volume.release_driver() else {
        panic!("{RELEASE_RULE}: a volume with every command returned was not released");
    };
    assert_eq!(proof, Quiesced::AllReturned, "{RELEASE_RULE}");
    assert_eq!(
        storage.readiness.state(),
        crate::storage::Readiness::Closed,
        "the first release that hands back the driver closed the storage's readiness"
    );
    drop((driver, out, reservation));
    assert_eq!(arena.release().map_err(|_| ()), Ok(Released::Complete));
}
