//! Acting while an upload's writes are in flight, a short write ends the upload
//! `Failed(DeviceError)`, a cancel `Failed(Cancelled)` and an invalidation `Failed(Contended)`, each with
//! the key `Missing`.
//!
//! Each test runs one scene. Client 0 uploads one key of two fragments and supplies both. The scene turns
//! until the owner has a write at the simulated disk that has not ended, and then one of five things
//! happens:
//!
//! - `FailWrites`: the disk fails every write of the upload at its submission, from the first one on, with
//!   a short count where the device's profile allows one and with an error status where it does not;
//! - `ShortWrites`: the disk gives a short count to every write of the upload that the device's profile lets
//!   land in part, and leaves the other writes alone, so a short count is the only failure the owner sees;
//! - `Cancel`: every write is held at its submission, client 0 cancels the upload, and the writes are
//!   released `HELD_TURNS` turns later;
//! - `Invalidate`: the owner invalidates the key;
//! - `Leave`: nothing, which is the control.
//!
//! The scene then turns `END_TURNS` more times, a small part of the turns the upload may wait
//! (`WAIT_US` is 300,000 turns of 100 microseconds), and the test reads two values: the outcome
//! client 0 reports for the upload, and what client 1 reads for the key. An upload that has no outcome
//! by then is reported as it stands, with no further wait, so an upload the owner never ended differs
//! from `Failed(DeviceError)`.
//!
//! A step that does not reach the state the test needs ends the run with `Err` naming the premise.
//! Each test takes its result out of the scene, lets the scene's fixtures go, and asserts afterwards,
//! so a failure ends in the test's own result line.

use super::adapters::{FRAGMENT, drive, drive_then, upload};
use super::fetch::Outcome;
use super::frame::Status;
use super::owner_tests::{PRINCIPALS, key, payload};
use super::put_tests::{Scene, scene};
use super::upload::UploadOutcome;
use crate::storage::device::sim::{Event, Fault};
use crate::storage::owner_fixture::SimControl;
use crate::storage::{DeviceStatus, Operation, WorkBudget};

/// The key every scene uploads.
const NAME: u8 = 6;
/// Microseconds the upload may wait for the owner: 300,000 turns.
const WAIT_US: u64 = 30_000_000;
/// Turns the upload gets to bring a write to the disk.
const START_TURNS: u64 = 20;
/// Turns the disk goes on failing the writes the owner submits.
const FAULT_TURNS: u64 = 20;
/// Turns the writes stay held after the cancel.
const HELD_TURNS: u64 = 20;
/// Turns the scene runs after the act, before the outcome is read.
const END_TURNS: u64 = 200;

/// What happens to the upload while its writes are in flight.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Leave,
    FailWrites,
    ShortWrites,
    Cancel,
    Invalidate,
}

/// What a run read: the outcome client 0 reports for the upload, the outcome of client 1's GET of
/// the key, and whether that GET returned the uploaded bytes.
#[derive(PartialEq, Debug)]
struct Ended {
    upload: Option<UploadOutcome>,
    read: Option<Outcome>,
    exact: bool,
}

/// Runs one upload under `act` and returns what it ended as, or `Err` naming a premise that failed.
fn run(scene: &mut Scene<'_, '_>, act: Act) -> Result<Ended, String> {
    let object = payload(2 * FRAGMENT, 70);
    let id = upload(scene, NAME, &object, WAIT_US);
    for index in 0..2 {
        let start = index as usize * FRAGMENT;
        if scene.clients[0]
            .supply(id, index, &object[start..start + FRAGMENT])
            .is_err()
        {
            return Err(format!("premise: fragment {index} was refused"));
        }
    }

    // Both closures act on each write right after the owner's poll submits it, before a device tick can
    // run it. A write the device's profile qualifies lands whole or not at all, so `FailWrites` fails it
    // with an error status in place of a short count and `ShortWrites` lets it land.
    let before = scene.control.events().len();
    let mut seen = before;
    let mut failed = 0u64;
    let mut fail = |control: &SimControl| {
        let events = control.events();
        for event in &events[seen..] {
            if let Event::Submitted(token, Operation::Write) = *event {
                if control.try_fault(token, Fault::Short { units: 1 }).is_ok() {
                    failed += 1;
                } else if act == Act::FailWrites {
                    control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                    failed += 1;
                }
            }
        }
        seen = events.len();
    };
    let mut held_seen = before;
    let mut held = Vec::new();
    let mut hold = |control: &SimControl| {
        let events = control.events();
        for event in &events[held_seen..] {
            if let Event::Submitted(token, Operation::Write) = *event {
                control.hold(token);
                held.push(token);
            }
        }
        held_seen = events.len();
    };

    let mut writing = false;
    for _ in 0..START_TURNS {
        drive_then(scene, 1, &mut |control, _| match act {
            Act::FailWrites | Act::ShortWrites => fail(control),
            Act::Cancel => hold(control),
            Act::Leave | Act::Invalidate => {}
        });
        let volume = scene.owner.volume_report();
        if volume.writes_submitted > volume.writes_done {
            writing = true;
            break;
        }
    }
    if !writing {
        return Err("premise: the owner brought no write of the upload to the disk".into());
    }
    if scene.clients[0].put_outcome(id).is_some() {
        return Err(format!(
            "premise: the upload ended before the act, {:?}",
            scene.clients[0].put_outcome(id)
        ));
    }

    match act {
        Act::Leave => {}
        Act::FailWrites | Act::ShortWrites => {
            drive_then(scene, FAULT_TURNS, &mut |control, _| fail(control));
            if failed == 0 {
                return Err("premise: the disk was told to fail no write".into());
            }
            // Under `ShortWrites` the owner's reading of the short count is what the test checks, so it is
            // no premise there.
            if act == Act::FailWrites && scene.owner.volume_report().writes_failed == 0 {
                return Err("premise: the owner saw no write fail".into());
            }
        }
        Act::Cancel => {
            scene.clients[0].cancel(id);
            drive_then(scene, HELD_TURNS, &mut |control, _| hold(control));
            if held.is_empty() {
                return Err("premise: the owner submitted no write to hold".into());
            }
            for &token in &held {
                scene.control.release(token);
            }
        }
        Act::Invalidate => {
            let mut budget = WorkBudget::new(1 << 12);
            if scene.owner.invalidate(&key(NAME), 4, &mut budget).is_err() {
                return Err("premise: the owner refused the invalidation".into());
            }
        }
    }
    drive(scene, END_TURNS);

    let upload = scene.clients[0].put_outcome(id);
    let (read, bytes) = scene.read(1, NAME, 1 << 16);
    Ok(Ended {
        upload,
        read,
        exact: bytes == object,
    })
}

/// The run's result, taken out of the scene before the test asserts on it.
fn ended(act: Act) -> Result<Ended, String> {
    let mut verdict = Err("the scene never ran its body".to_owned());
    scene(&PRINCIPALS, |mut scene| {
        verdict = run(&mut scene, act);
    });
    verdict
}

#[unit_fixture]
/// What must hold of an upload that ended `status`: that failure, and the key `Missing`.
fn failed_and_missing(status: Status) -> Result<Ended, String> {
    Ok(Ended {
        upload: Some(UploadOutcome::Failed(status)),
        read: Some(Outcome::Missing),
        exact: false,
    })
}

/// Every write of the upload fails at the disk while it is in flight. The owner ends the upload
/// `Failed(DeviceError)` within `END_TURNS` turns, and client 1 reads the key `Missing`.
#[test]
fn a_write_failed_at_the_device_ends_the_upload_device_error_and_the_key_missing() {
    let verdict = ended(Act::FailWrites);
    assert_eq!(
        verdict,
        failed_and_missing(Status::DeviceError),
        "a short write ends Failed(DeviceError) with the key Missing"
    );
}

/// A short count is the only failure: the disk gives one to each write the device's profile lets land in
/// part and leaves the others alone. The owner ends the upload `Failed(DeviceError)` within `END_TURNS`
/// turns, and client 1 reads the key `Missing`. An owner that takes a short write for a whole one publishes
/// the upload here.
#[test]
fn a_short_write_alone_ends_the_upload_device_error_and_the_key_missing() {
    let verdict = ended(Act::ShortWrites);
    assert_eq!(
        verdict,
        failed_and_missing(Status::DeviceError),
        "a short count on a write ends Failed(DeviceError) with the key Missing"
    );
}

/// The client cancels the upload while every write of it is held at the disk. The upload ends
/// `Failed(Cancelled)`, and client 1 reads the key `Missing` after the writes are released.
#[test]
fn a_cancel_during_the_writes_ends_the_upload_cancelled_and_the_key_missing() {
    let verdict = ended(Act::Cancel);
    assert_eq!(
        verdict,
        failed_and_missing(Status::Cancelled),
        "a cancel ends Failed(Cancelled) with the key Missing"
    );
}

/// The owner invalidates the key while a write of the upload is in flight. The upload ends
/// `Failed(Contended)`, and client 1 reads the key `Missing`.
#[test]
fn an_invalidation_during_the_writes_ends_the_upload_contended_and_the_key_missing() {
    let verdict = ended(Act::Invalidate);
    assert_eq!(
        verdict,
        failed_and_missing(Status::Contended),
        "an invalidation ends Failed(Contended) with the key Missing"
    );
}

/// The control: the same upload, left alone through the same turns, publishes, and
/// client 1 reads back its exact bytes.
#[test]
fn the_same_upload_left_alone_publishes_and_reads_back_exact() {
    let verdict = ended(Act::Leave);
    assert_eq!(
        verdict,
        Ok(Ended {
            upload: Some(UploadOutcome::Published),
            read: Some(Outcome::Complete),
            exact: true,
        }),
        "the upload nobody acted on"
    );
}
