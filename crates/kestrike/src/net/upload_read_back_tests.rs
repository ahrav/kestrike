//! After a scenario, a second client reads every uploaded key back. A `Published` upload
//! returns its exact bytes, a `Failed` or `NotStarted` upload reads `Missing`, an outcome that is not
//! settled is an error of the test, and a datagram altered after its send on either link fails the run.
//!
//! One scene, client 0 uploading three distinct keys over a link that loses, duplicates and delays
//! datagrams in both directions:
//!
//! - key `KEPT` is supplied whole and left to publish;
//! - key `UNSENT` is cancelled in the turn it was started, before any poll could send its BEGIN;
//! - key `CROSSED` is supplied whole while every write the owner submits for it is held at the simulated
//!   disk. Once the client holds the owner's receipt of every fragment, and the key is still unreadable,
//!   the client cancels it. The held writes are released `HELD_TURNS` turns later.
//!
//! The scenario saves the `KEPT` and `UNSENT` outcomes for the oracle before retirement clears them.
//!
//! `upload_tests::Oracle` compares the client-reported outcome for each key with what client 1 reads back and
//! uses the links' counts of datagrams altered after send. The oracle accepts either outcome of the cancelled
//! upload: the cancel of `CROSSED` races the owner's publication, and either end agrees with the read-back
//! as long as the client reports the one the owner reached.
//!
//! A second test runs the same steps and leaves `CROSSED` to publish after the release.
//!
//! Each test decides its verdict inside the scene, lets the scene's fixtures go, and asserts afterwards, so
//! a failure ends in the test's own result line.

use super::adapters::{FRAGMENT, drive, drive_then, upload};
use super::link::Faults;
use super::owner_tests::{PRINCIPALS, key, payload};
use super::put_tests::{Scene, scene};
use super::requests::RequestId;
use super::upload::UploadOutcome;
use super::upload_tests::Oracle;
use crate::storage::CacheVersion;
use crate::storage::owner_fixture::write_tokens;

/// The key left to publish.
const KEPT: u8 = 20;
/// The key cancelled before any send.
const UNSENT: u8 = 21;
/// The key whose cancel crosses the owner's held writes.
const CROSSED: u8 = 22;

/// Microseconds each upload may wait for the owner.
const WAIT_US: u64 = 30_000_000;
/// Turns a supplied upload gets to reach the state its step waits for.
const SETTLE_TURNS: u64 = 3_000;
/// Turns the owner's writes stay held after the cancel, or after the full receipt in the second test.
const HELD_TURNS: u64 = 20;

/// Loss, duplication and delay on client 0's link, in both directions.
const LOSSY: Faults = Faults {
    loss: 20,
    duplicate: 10,
    reorder: 0,
    delay: 3,
    stale: 0,
    truncate: 0,
    would_block: 0,
    error: 0,
    burst: 0,
    resend_loss: 0,
};

fn count(object: &[u8]) -> u32 {
    object.len().div_ceil(FRAGMENT) as u32
}

/// Supplies the fragments of `object` from `next` on, stopping at the first the client refuses.
pub(super) fn supply(scene: &mut Scene<'_, '_>, id: RequestId, object: &[u8], next: &mut u32) {
    while *next < count(object) {
        let start = *next as usize * FRAGMENT;
        let piece = &object[start..object.len().min(start + FRAGMENT)];
        if scene.clients[0].supply(id, *next, piece).is_err() {
            break;
        }
        *next += 1;
    }
}

/// Whether client 0 holds the owner's cumulative receipt of every fragment of `object`.
fn acknowledged(scene: &Scene<'_, '_>, id: RequestId, object: &[u8]) -> bool {
    scene.clients[0]
        .put_receipt(id)
        .is_some_and(|(_, base, _)| base >= count(object))
}

/// Runs the scenario and returns its judgment. `cancel_crossed` cancels `CROSSED` under the held writes;
/// without it the upload is left to publish after the release. A step that did not reach the state the
/// scenario needs returns `Err` naming it as a premise.
fn scenario(scene: &mut Scene<'_, '_>, cancel_crossed: bool) -> Result<(), String> {
    scene.nets[0].borrow_mut().set_faults(0, LOSSY);
    scene.nets[0].borrow_mut().set_faults(1, LOSSY);

    let unsent_object = payload(FRAGMENT, 91);
    let unsent = scene.clients[0]
        .put(key(UNSENT), CacheVersion(0), scene.turn * 100, WAIT_US)
        .map_err(|refused| format!("premise: the unsent PUT was refused, {refused:?}"))?;
    scene.clients[0].cancel(unsent);
    let unsent_outcome = scene.clients[0].put_outcome(unsent);
    if !scene.clients[0].retire(unsent) {
        return Err(format!(
            "premise: the unsent PUT did not retire, {unsent_outcome:?}"
        ));
    }

    let kept_object = payload(3 * FRAGMENT - 100, 90);
    let kept = upload(scene, KEPT, &kept_object, WAIT_US);
    let mut next = 0;
    for _ in 0..SETTLE_TURNS {
        supply(scene, kept, &kept_object, &mut next);
        drive(scene, 1);
        if scene.clients[0].put_outcome(kept).is_some() {
            break;
        }
    }
    let kept_outcome = scene.clients[0].put_outcome(kept);
    if kept_outcome != Some(UploadOutcome::Published) {
        return Err(format!(
            "premise: the upload left alone did not publish, {kept_outcome:?}"
        ));
    }
    // `kept` can report `Published` before `retire(kept)` succeeds.
    let mut retired = false;
    for _ in 0..SETTLE_TURNS {
        retired = scene.clients[0].retire(kept);
        if retired {
            break;
        }
        drive(scene, 1);
    }
    if !retired {
        return Err("premise: the published upload did not retire".into());
    }

    let crossed_object = payload(2 * FRAGMENT, 92);
    let crossed = upload(scene, CROSSED, &crossed_object, WAIT_US);
    let before = write_tokens(&scene.control).len();
    let mut held = Vec::new();
    // Each write is held right after the owner's poll submits it, before a device tick can run it.
    let mut hold = |control: &crate::storage::owner_fixture::SimControl| {
        for token in write_tokens(control).split_off(before + held.len()) {
            control.hold(token);
            held.push(token);
        }
    };
    let mut next = 0;
    for _ in 0..SETTLE_TURNS {
        supply(scene, crossed, &crossed_object, &mut next);
        drive_then(scene, 1, &mut |control, _| hold(control));
        if acknowledged(scene, crossed, &crossed_object) {
            break;
        }
    }
    if !acknowledged(scene, crossed, &crossed_object) {
        return Err("premise: the owner did not acknowledge every fragment".into());
    }
    if scene.clients[0].put_outcome(crossed).is_some() || scene.visible(CROSSED) {
        return Err("premise: the upload ended or published under its held writes".into());
    }
    if cancel_crossed {
        scene.clients[0].cancel(crossed);
    }
    drive_then(scene, HELD_TURNS, &mut |control, _| hold(control));
    if held.is_empty() {
        return Err("premise: the owner submitted no write to hold".into());
    }
    for &token in &held {
        scene.control.release(token);
    }
    for _ in 0..SETTLE_TURNS {
        if scene.clients[0].put_outcome(crossed).is_some() {
            break;
        }
        drive(scene, 1);
    }
    // The owner finishes whatever the release let run before the read-back starts.
    drive(scene, 200);

    let faults = scene.nets[0].borrow();
    let seen = |side: usize| {
        let report = faults.report(side);
        [report.lost, report.duplicated, report.delayed]
    };
    let (toward_client, toward_owner) = (seen(0), seen(1));
    drop(faults);
    if toward_client.contains(&0) || toward_owner.contains(&0) {
        return Err(format!(
            "premise: the link lost, duplicated and delayed {toward_client:?} datagrams toward the client and \
             {toward_owner:?} toward the owner"
        ));
    }

    let crossed_outcome = scene.clients[0].put_outcome(crossed);
    if !cancel_crossed && crossed_outcome != Some(UploadOutcome::Published) {
        return Err(format!(
            "premise: the upload nobody cancelled did not publish, {crossed_outcome:?}"
        ));
    }
    let mut oracle = Oracle::default();
    oracle.record(KEPT, &kept_object, kept_outcome);
    oracle.record(UNSENT, &unsent_object, unsent_outcome);
    oracle.record(CROSSED, &crossed_object, crossed_outcome);
    oracle
        .check(scene)
        .map_err(|breach| format!("outcome against read-back: {breach:?}"))
}

/// The scenario's judgment, taken out of the scene before the test asserts on it.
fn judged(cancel_crossed: bool) -> Result<(), String> {
    let mut verdict = Err("the scene never ran its body".to_owned());
    scene(&PRINCIPALS, |mut scene| {
        verdict = scenario(&mut scene, cancel_crossed);
    });
    verdict
}

/// Three uploads over a lossy link end three ways, one of them by a cancel that crosses the owner's held
/// writes after its full receipt, and client 1's read of every key agrees with the outcome client 0
/// reports: a key the owner went on to publish is never reported as one that did not start.
#[test]
fn every_upload_outcome_agrees_with_the_second_clients_read_back() {
    let verdict = judged(true);
    assert_eq!(verdict, Ok(()), "outcome against read-back");
}

/// The same steps with no cancel of the third upload: its held writes are released, it publishes, and the
/// read-back returns the exact bytes of both published keys and `Missing` for the unsent one.
#[test]
fn every_upload_left_alone_publishes_and_reads_back_exact() {
    let verdict = judged(false);
    assert_eq!(verdict, Ok(()), "outcome against read-back");
}
