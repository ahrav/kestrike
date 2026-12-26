//! Resends of an upload's BEGIN and PREPARE to a silent owner, and of the PUT CANCEL that follows them.
//!
//! A BEGIN or
//! PREPARE is resent every `retry_us`, at most `attempts` times after its first send; the count restarts at
//! `prepare`; and an upload that sent none of its fragments then sends PUT CANCEL, a first send and at most
//! `attempts` resends one interval apart, before a silent owner ends it `Unknown`.
//!
//! One upload runs on an upload core of `ATTEMPTS` resends and a retry interval of `RETRY_US`. The scenario
//! steps the core every half interval: a tick, a poll whose send takes every frame, and the transport's
//! report that the frames were handed over. It records the time and kind of each frame sent and the step at
//! which the upload was first decided.
//!
//! With no reply at all the BEGIN goes out `ATTEMPTS + 1` times, one interval apart, the PUT CANCEL as often
//! from one interval after the last BEGIN, and the tick one interval after the last CANCEL ends the upload
//! `Unknown`. When the AUTHORITY arrives only after the BEGIN went
//! out `begins` times, and `prepare` then queues the PREPARE, the PREPARE goes out `ATTEMPTS + 1` times as
//! well, its first send and `ATTEMPTS` resends one interval apart, and the CANCEL's ladder follows it before
//! the upload ends `Unknown`: the
//! sends the BEGIN used do not count against the PREPARE, nor the PREPARE's against the CANCEL. The scenario
//! runs that with two BEGINs and with every BEGIN the budget allows.
//!
//! The silent-owner test is also the counterpart: the same steps with no AUTHORITY and so no `prepare`.
//!
//! Each test computes what the core did into a plain value inside `episode`, which drops the core before it
//! returns, and asserts last.

use crate::storage::{CacheVersion, EngineBudget};

use super::client_namespace::ClientRequests;
use super::datagram::PeerId;
use super::fetch::Releases;
use super::frame::{Header, Kind};
use super::owner_tests::key;
use super::requests::RequestTable;
use super::serve::header;
use super::session::{Admitted, Caps};
use super::upload::{UploadConfig, UploadCore, UploadOutcome};

/// Microseconds a sent BEGIN, PREPARE or PUT CANCEL waits for its reply before the next resend.
const RETRY_US: u64 = 1_000;
/// Resends of a BEGIN, PREPARE or PUT CANCEL after its first send. At least 2.
const ATTEMPTS: u32 = 3;
/// The scenario steps the core twice per retry interval, so a resend that came early would show.
const STEP_US: u64 = RETRY_US / 2;
/// The upload's wait: its deadline is far past the last step.
const WAIT_US: u64 = 1_000_000;
/// The client's session with the owner.
const SESSION: Admitted = Admitted {
    peer: PeerId(0),
    epoch: 1,
    caps: Caps {
        slots: 4,
        window: 4,
    },
};

/// What the AUTHORITY and the `prepare` after it did.
#[derive(Debug, PartialEq, Eq)]
struct Prepared {
    /// The time the AUTHORITY arrived and `prepare` ran.
    at_us: u64,
    /// Whether the core took the AUTHORITY.
    authority_taken: bool,
    /// The upload's send count before `prepare`.
    sends_before: Option<u64>,
    /// Whether `prepare` accepted the lengths.
    prepared: bool,
    /// The upload's send count after `prepare`.
    sends_after: Option<u64>,
}

/// What one episode did.
#[derive(Debug)]
struct Seen {
    /// The time and kind of each frame the core sent, in order.
    sent: Vec<(u64, Kind)>,
    /// The AUTHORITY step, when the episode has one.
    prepared: Option<Prepared>,
    /// The time of the first step after which the upload was decided, and its outcome then.
    decided: Option<(u64, UploadOutcome)>,
    /// The upload's outcome after the last step.
    outcome: Option<UploadOutcome>,
}

/// Polls the core at `now_us` with a send that takes every frame, records each frame's kind under `now_us`,
/// and reports the frames handed over.
fn poll(
    core: &mut UploadCore<'_>,
    requests: &mut ClientRequests<'_>,
    wire: u64,
    now_us: u64,
    sent: &mut Vec<(u64, Kind)>,
) {
    let before = sent.len();
    core.poll(requests, now_us, 8, |_, header| {
        sent.push((now_us, header.kind));
        true
    });
    if sent.len() > before {
        core.handed(requests, (SESSION.peer, wire), true, true);
    }
}

/// Runs one upload against an owner that never answers, except that, when `begins` is set, its AUTHORITY
/// arrives in the step that sent the BEGIN for the `begins`-th time and `prepare` follows at once.
fn episode(begins: Option<usize>) -> Seen {
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut budget = EngineBudget::new(1 << 20);
    let mut requests =
        ClientRequests::new(RequestTable::new(4, 1, 4), &releases, &mut budget).unwrap();
    let config = UploadConfig {
        retry_us: RETRY_US,
        attempts: ATTEMPTS,
    };
    let mut core = UploadCore::new(config, Box::default(), &mut requests, &mut budget).unwrap();
    let id = core
        .put(&mut requests, SESSION, key(6), CacheVersion(0), 0, WAIT_US)
        .unwrap();
    let wire = requests.upload(id).unwrap().wire();
    let mut sent = Vec::new();
    let (mut prepared, mut decided) = (None, None);
    // Enough steps for every BEGIN, every PREPARE, every CANCEL, the deciding tick and two intervals more.
    let steps = (3 * u64::from(ATTEMPTS) + 4) * RETRY_US / STEP_US;
    for step in 0..=steps {
        let now_us = step * STEP_US;
        core.tick(&mut requests, now_us);
        poll(&mut core, &mut requests, wire, now_us, &mut sent);
        let begun = sent
            .iter()
            .filter(|frame| frame.1 == Kind::PutBegin)
            .count();
        if prepared.is_none() && begins == Some(begun) {
            let authority = Header {
                allocation: 5,
                ..header(Kind::PutAuthority, wire, key(6))
            };
            let authority_taken = core.receive(&mut requests, SESSION, &authority, now_us);
            let sends_before = UploadCore::sends(&requests, id);
            let accepted = core.prepare(&mut requests, id, 0, 100, 60_000).is_ok();
            prepared = Some(Prepared {
                at_us: now_us,
                authority_taken,
                sends_before,
                prepared: accepted,
                sends_after: UploadCore::sends(&requests, id),
            });
            poll(&mut core, &mut requests, wire, now_us, &mut sent);
        }
        if decided.is_none() {
            decided = core.outcome(&requests, id).map(|outcome| (now_us, outcome));
        }
    }
    let outcome = core.outcome(&requests, id);
    drop(core);
    Seen {
        sent,
        prepared,
        decided,
        outcome,
    }
}

/// The times of `count` sends one retry interval apart, the first at `from_us`.
fn one_interval_apart(kind: Kind, from_us: u64, count: u64) -> Vec<(u64, Kind)> {
    (0..count)
        .map(|nth| (from_us + nth * RETRY_US, kind))
        .collect()
}

/// A BEGIN no owner answers goes out `ATTEMPTS + 1` times, one retry interval apart. The upload has no shape
/// then, so its PUT CANCEL goes out as often from one interval after the last BEGIN, and the tick one
/// interval after the last CANCEL ends the upload `Unknown`. This is also the counterpart of the two tests
/// below: the same steps with no AUTHORITY and no `prepare`.
#[test]
fn a_begin_to_a_silent_owner_and_then_its_cancel_are_each_sent_attempts_plus_one_times_an_interval_apart()
 {
    let seen = episode(None);
    let sends = u64::from(ATTEMPTS) + 1;
    let mut ladders = one_interval_apart(Kind::PutBegin, 0, sends);
    ladders.extend(one_interval_apart(Kind::PutCancel, sends * RETRY_US, sends));
    assert_eq!(
        seen.sent, ladders,
        "the BEGIN and then the CANCEL are each sent once and resent {ATTEMPTS} times, one interval apart: \
         {seen:?}"
    );
    assert_eq!(
        (seen.decided, seen.outcome),
        (
            Some((2 * sends * RETRY_US, UploadOutcome::Unknown)),
            Some(UploadOutcome::Unknown)
        ),
        "the tick one interval after the last CANCEL ends the upload Unknown: {seen:?}"
    );
}

/// What an episode whose AUTHORITY arrives after `begins` BEGINs shows: the PREPARE is sent
/// `ATTEMPTS + 1` times, one interval apart, then the PUT CANCEL as often, and the upload then ends
/// `Unknown`.
fn the_prepare_gets_its_own_resends_after(begins: usize) {
    let seen = episode(Some(begins));
    let at_us = (begins as u64 - 1) * RETRY_US;
    let sends = u64::from(ATTEMPTS) + 1;
    let (begun, after): (Vec<_>, Vec<_>) = seen
        .sent
        .iter()
        .copied()
        .partition(|frame| frame.1 == Kind::PutBegin);
    assert_eq!(
        begun,
        one_interval_apart(Kind::PutBegin, 0, begins as u64),
        "premise: the BEGIN went out {begins} times, one interval apart, before its AUTHORITY: {seen:?}"
    );
    assert_eq!(
        seen.prepared.as_ref().map(|step| (
            step.at_us,
            step.authority_taken,
            step.sends_before,
            step.prepared
        )),
        Some((at_us, true, Some(begins as u64), true)),
        "premise: the AUTHORITY arrived in the step of the last BEGIN, with every BEGIN counted, and \
         `prepare` accepted the lengths: {seen:?}"
    );
    let mut ladders = one_interval_apart(Kind::PutPrepare, at_us, sends);
    ladders.extend(one_interval_apart(
        Kind::PutCancel,
        at_us + sends * RETRY_US,
        sends,
    ));
    assert_eq!(
        after, ladders,
        "the PREPARE and then the CANCEL are each sent once and resent {ATTEMPTS} times, one interval apart, \
         whatever number of BEGINs went before: {seen:?}"
    );
    assert_eq!(
        seen.prepared.as_ref().and_then(|step| step.sends_after),
        Some(0),
        "`prepare` restarts the send count: {seen:?}"
    );
    assert_eq!(
        (seen.decided, seen.outcome),
        (
            Some((at_us + 2 * sends * RETRY_US, UploadOutcome::Unknown)),
            Some(UploadOutcome::Unknown)
        ),
        "the tick one interval after the last CANCEL ends the upload Unknown: {seen:?}"
    );
}

/// An upload whose BEGIN went out twice before its AUTHORITY still sends its PREPARE `ATTEMPTS + 1` times.
#[test]
fn a_prepare_after_two_begins_is_sent_attempts_plus_one_times_before_the_upload_ends_unknown() {
    the_prepare_gets_its_own_resends_after(2);
}

/// An upload whose BEGIN used every send its budget allows before its AUTHORITY still sends its PREPARE
/// `ATTEMPTS + 1` times.
#[test]
fn a_prepare_after_every_begin_resend_is_sent_attempts_plus_one_times_before_the_upload_ends_unknown()
 {
    the_prepare_gets_its_own_resends_after(ATTEMPTS as usize + 1);
}
