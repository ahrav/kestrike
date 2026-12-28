//! The wait an upload gives a reply follows the owner's answer time, and the configured interval is its
//! low end.
//!
//! The core keeps a smoothed answer time and its deviation as a retransmission timer does (RFC 6298): the
//! first sample `R` sets the smoothed time to `R` and the deviation to `R / 2`, and a wait is the smoothed
//! time and four deviations where that passes `retry_us`. A wait whose retry timer fired gives no sample,
//! since its reply may answer either send; it doubles the next wait instead (Karn's rule).
//!
//! Each case drives one upload core over a client namespace with no network, 100 microseconds a step. A step
//! takes the owner's reply that is due, supplies every fragment the core admits, ticks, and sends every
//! control frame and every fragment that is due, in the order of a client's turn. It records the time, the
//! kind and the fragment index of each frame sent. The expected frames are worked by hand from the rule
//! above and from the times of the scripted replies.
//!
//! The wrong implementation both cases reject is the fixed interval: a wait of `retry_us` whatever the owner's
//! answer time, under which the first case resends its PREPARE and its held fragments 500 microseconds behind
//! each reply, and the second resends its PREPARE each 500 microseconds.

use crate::storage::owner_fixture::arena;
use crate::storage::{CacheVersion, EngineBudget};

use super::client_namespace::ClientRequests;
use super::fetch::Releases;
use super::frame::Kind;
use super::geometry::FRAGMENT_LEN;
use super::memory::sources;
use super::owner_tests::{key, payload};
use super::requests::RequestTable;
use super::upload::{UploadConfig, UploadCore, UploadOutcome};
use super::upload_tests::{SESSION, reply};

const FRAGMENT: usize = FRAGMENT_LEN as usize;
/// The configured interval, under the owner's answer time of the first case.
const RETRY_US: u64 = 500;
const ATTEMPTS: u32 = 3;
const STEP_US: u64 = 100;
/// The core's source slots, and the fragments the owner receipts with each ACK.
const SLOTS: u32 = 4;
const FRAGMENTS: u32 = 12;

/// One reply of the scripted owner.
#[derive(Clone, Copy, Debug)]
enum Reply {
    /// The AUTHORITY, after which the case prepares the upload.
    Authority,
    /// The READY, which grants every fragment.
    Ready,
    /// The ACK whose receipt index is the value.
    Ack(u32),
    Result,
}

/// What one episode did.
#[derive(Debug)]
struct Seen {
    /// The time, the kind and, for a fragment, the index of each frame the core sent, in order.
    sent: Vec<(u64, Kind, Option<u32>)>,
    /// The time of the first step after which the upload was decided, and its outcome then.
    decided: Option<(u64, UploadOutcome)>,
}

/// Runs one upload of [`FRAGMENTS`] fragments against an owner whose replies arrive at the times `script`
/// gives, through the step at `until_us`.
fn episode(script: &[(u64, Reply)], until_us: u64) -> Seen {
    let shared = arena(SLOTS);
    let mut budget = EngineBudget::new(1 << 20);
    let held = sources(&shared, SLOTS, &mut budget).unwrap();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut requests =
        ClientRequests::new(RequestTable::new(4, 1, 4), &releases, &mut budget).unwrap();
    let config = UploadConfig {
        retry_us: RETRY_US,
        attempts: ATTEMPTS,
    };
    let mut core = UploadCore::new(config, held, &mut requests, &mut budget).unwrap();
    let id = core
        .put(
            &mut requests,
            SESSION,
            key(6),
            CacheVersion(0),
            0,
            1_000_000,
        )
        .unwrap();
    let wire = requests.upload(id).unwrap().wire();
    let object = payload(FRAGMENTS as usize * FRAGMENT, 41);
    let (mut sent, mut decided, mut next) = (Vec::new(), None, 0u32);
    let mut prepared = false;
    for step in 0..=until_us / STEP_US {
        let now_us = step * STEP_US;
        for &(_, due) in script.iter().filter(|(at_us, _)| *at_us == now_us) {
            let frame = match due {
                Reply::Authority => reply(id, &requests, Kind::PutAuthority, |_| {}),
                Reply::Ready => reply(id, &requests, Kind::PutReady, |ready| {
                    ready.grant = ready.count;
                }),
                Reply::Ack(index) => reply(id, &requests, Kind::PutAck, |ack| {
                    (ack.index, ack.grant) = (index, ack.count);
                }),
                Reply::Result => reply(id, &requests, Kind::PutResult, |_| {}),
            };
            assert!(
                core.receive(&mut requests, SESSION, &frame, now_us),
                "the core takes the {due:?} at {now_us}"
            );
            if matches!(due, Reply::Authority) {
                core.prepare(&mut requests, id, 0, FRAGMENTS * FRAGMENT_LEN, 60_000)
                    .unwrap();
                prepared = true;
            }
        }
        while prepared && next < FRAGMENTS {
            let at = next as usize * FRAGMENT;
            if core
                .supply(&mut requests, id, next, &object[at..at + FRAGMENT])
                .is_err()
            {
                break;
            }
            next += 1;
        }
        core.tick(&mut requests, now_us, &0);
        let before = sent.len();
        core.poll(&mut requests, now_us, 8, |_, header| {
            sent.push((now_us, header.kind, None));
            true
        });
        if sent.len() > before {
            core.handed(&mut requests, (SESSION.peer, wire), true, true);
        }
        core.data(&mut requests, 8, |_, header, _, _| {
            sent.push((now_us, Kind::PutData, Some(header.index)));
            true
        });
        if decided.is_none() {
            decided = core.outcome(&requests, id).map(|outcome| (now_us, outcome));
        }
    }
    drop(core);
    Seen { sent, decided }
}

/// The fragments `from..from + SLOTS`, each sent at `at_us`.
fn window(at_us: u64, from: u32) -> impl Iterator<Item = (u64, Kind, Option<u32>)> {
    (from..from + SLOTS).map(move |index| (at_us, Kind::PutData, Some(index)))
}

/// An owner answers each frame and each window 800 microseconds behind it, under an interval of 500.
///
/// - The BEGIN of time 0 is resent at 500, and its AUTHORITY arrives at 800, behind that resend: no sample,
///   and the next wait is doubled to 1,000.
/// - The PREPARE goes out at 800 and its READY arrives at 1,600, ahead of the doubled wait's end at 1,800:
///   the sample is 800, so the smoothed time is 800, the deviation 400 and the wait 800 + 4 × 400 = 2,400.
/// - Each ACK arrives 800 behind the READY or the ACK before it, at 2,400, 3,200 and 4,000, a sample of 800
///   each, under waits of 2,400, then 800 + 4 × 300 = 2,000, then 800 + 4 × 225 = 1,700.
/// - The full receipt of 4,000 leaves a wait of 800 + 4 × 168 = 1,472, and the RESULT arrives at 4,800.
///
/// So the core sends the BEGIN twice, the PREPARE once and each fragment once.
#[test]
fn an_owner_slower_than_the_interval_draws_one_resend_and_then_each_frame_once() {
    let script = [
        (800, Reply::Authority),
        (1_600, Reply::Ready),
        (2_400, Reply::Ack(4)),
        (3_200, Reply::Ack(8)),
        (4_000, Reply::Ack(12)),
        (4_800, Reply::Result),
    ];
    let seen = episode(&script, 5_000);
    let expected: Vec<_> = [
        (0, Kind::PutBegin, None),
        (500, Kind::PutBegin, None),
        (800, Kind::PutPrepare, None),
    ]
    .into_iter()
    .chain(window(1_600, 0))
    .chain(window(2_400, 4))
    .chain(window(3_200, 8))
    .collect();
    assert_eq!(
        seen.sent, expected,
        "one BEGIN resend ahead of the first sample, then each frame once: {seen:?}"
    );
    assert_eq!(
        seen.decided,
        Some((4_800, UploadOutcome::Published)),
        "the RESULT publishes: {seen:?}"
    );
}

/// An owner answers the BEGIN 300 microseconds behind it and then nothing. The sample is 300, so the
/// smoothed time is 300, the deviation 150 and the wait 300 + 4 × 150 = 900, above the interval of 500: the
/// PREPARE of time 300 is resent `ATTEMPTS` times, 900 apart, and the tick 900 behind the last ends the
/// upload `Unknown`.
#[test]
fn a_prepare_to_an_owner_that_answered_once_is_resent_at_the_measured_wait() {
    let seen = episode(&[(300, Reply::Authority)], 4_500);
    let sends = u64::from(ATTEMPTS) + 1;
    let expected: Vec<_> = std::iter::once((0, Kind::PutBegin, None))
        .chain((0..sends).map(|nth| (300 + nth * 900, Kind::PutPrepare, None)))
        .collect();
    assert_eq!(
        seen.sent, expected,
        "the PREPARE is sent once and resent {ATTEMPTS} times, 900 apart: {seen:?}"
    );
    assert_eq!(
        seen.decided,
        Some((300 + sends * 900, UploadOutcome::Unknown)),
        "the tick one wait behind the last resend ends the upload Unknown: {seen:?}"
    );
}
