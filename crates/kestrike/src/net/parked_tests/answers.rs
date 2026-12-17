//! A GET parked behind a fill of its key waits for the fill while its owner
//! answers, end to end: one owner and its two clients over the scene's
//! simulated link and scripted clock, client 0 uploading the object and
//! client 1 reading it.

use crate::net::fetch::{FetchConfig, Outcome};
use crate::net::frame::{Kind, parse};
use crate::net::owner_tests::{PRINCIPALS, client_config};
use crate::net::put_tests::{Scene, scene};
use crate::net::upload::UploadOutcome;
use crate::sim::round::Actor;
use crate::storage::Crc32c;

use super::{finish_upload, get, open_upload, uploaded};

/// Microseconds of the scene's clock one turn takes.
const TURN_US: u64 = 100;

/// The wait each reading GET names, far behind every ladder the cases run.
const WAIT_US: u64 = 30_000_000;

/// The length of a fetch ladder under `fetch`, in microseconds: the waits
/// ahead of each of its `attempts` resends and the wait behind the last,
/// `retry_us × Σ(i = 0..attempts) 2^min(i, 3)`.
fn ladder_us(fetch: &FetchConfig) -> u64 {
    (0..=fetch.attempts)
        .map(|resend| fetch.retry_us << resend.min(3))
        .sum()
}

/// One turn that polls both clients before the owner, adding to `cancels`
/// the CANCEL frames client 1 sent in it: the datagrams its poll queued
/// toward the owner behind those already in flight.
fn turn(scene: &mut Scene<'_, '_>, cancels: &mut u32) {
    let crc = Crc32c::detect();
    scene.turn_with(&mut [
        (Actor::Client(0), &mut |clients, _, now| {
            let _ = clients[0].poll(now);
        }),
        (Actor::Client(1), &mut |clients, nets, now| {
            let in_flight = nets[1].borrow().pending(1);
            let _ = clients[1].poll(now);
            let mut at = 0;
            nets[1].borrow_mut().retain(1, |bytes| {
                let cancel =
                    parse(crc, bytes, false).is_ok_and(|frame| frame.header().kind == Kind::Cancel);
                *cancels += u32::from(at >= in_flight && cancel);
                at += 1;
                true
            });
        }),
    ]);
}

/// A healthy owner whose fill publishes behind the end of the reader's
/// ladder and ahead of its deadline: the fill stays open for a ladder and a
/// tenth of one from the GET's admission, and the GET then ends `Complete`
/// with the published bytes, its reader having sent no CANCEL.
fn a_slow_fill() {
    scene(&PRINCIPALS, |mut scene| {
        let (put, object) = open_upload(&mut scene);
        let id = get(&mut scene, 1, WAIT_US);
        let ladder = ladder_us(&client_config(1).fetch);
        let mut cancels = 0;
        for _ in 0..(ladder + ladder / 10) / TURN_US {
            turn(&mut scene, &mut cancels);
        }
        finish_upload(&mut scene, put, &object);
        let mut bytes = Vec::new();
        for _ in 0..2_000 {
            if scene.clients[1].outcome(id).is_some() {
                break;
            }
            turn(&mut scene, &mut cancels);
            while let Some(fragment) = scene.clients[1].take(id) {
                bytes.extend_from_slice(fragment.bytes());
            }
        }
        assert_eq!(
            uploaded(&mut scene, put),
            Some(UploadOutcome::Published),
            "premise: the owner is healthy and its fill publishes"
        );
        let outcome = scene.clients[1].outcome(id);
        assert!(
            outcome == Some(Outcome::Complete) && bytes == object && cancels == 0,
            "a get parked behind a slow fill waits for it: {outcome:?} with {} of {} bytes, and {cancels} CANCEL sent",
            bytes.len(),
            object.len()
        );
    });
}

#[test]
fn a_get_parked_behind_a_slow_fill_completes_with_its_bytes_and_sends_no_cancel() {
    a_slow_fill();
}
