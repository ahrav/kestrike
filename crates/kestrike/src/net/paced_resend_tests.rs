//! Over any
//! interval of `t` seconds a pacer admits at most `burst + rate * t` datagrams, and a retransmitted DATA
//! fragment is one of them.
//!
//! One request on the owner's transfer core, whose pacers hold a burst of two datagrams and refill at one
//! datagram per millisecond, reads a payload of six fragments. Each test ticks and polls the core once
//! per millisecond and records every frame a poll sends with the poll's time. The first sends take six
//! milliseconds: START and the first fragment from the burst, then one fragment per refill. Two milliseconds
//! later, with the peer's bucket full again, the client's one ACK arrives and decides the episode:
//!
//! - an ACK for START alone, after which the retry round at the retry interval resends all six fragments;
//! - an ACK whose receipt mask shows the last fragment held, which queues the five below it as holes at once;
//! - the control without loss, an ACK for all six fragments, after which the core sends COMPLETE and resends
//!   nothing.
//!
//! What each test checks: for every pair of poll times, the frames sent to the peer from the first through
//! the second number at most the burst plus the rate times the span between them. A span of zero is one poll,
//! which sends at most the burst. The bound comes from the test's own configuration, not from the pacer.
//!
//! Each test computes what the core did into a plain value inside `episode`, which drops the core before it
//! returns, and asserts last.

use crate::storage::EngineBudget;

use super::frame::Kind;
use super::requests::RequestTable;
use super::serve::{GetOutcome, Manifest, ReadEnd, ServeConfig};
use super::serve_tests::{CONFIG, Core, ack, get, payload, session};
use super::served::Request;

/// The pacer's burst, in datagrams.
const BURST: u64 = 2;
/// The pacer's refill rate, in datagrams per second: one per `STEP_US`.
const RATE_PER_SEC: u64 = 1_000;
/// The time between two polls, and the pacer's refill interval.
const STEP_US: u64 = 1_000;
/// The retry interval: ten refill intervals, so the bucket is full when a retry falls due.
const RETRY_US: u64 = 10_000;
/// Fragments of the payload: more than the burst.
const FRAGMENTS: u32 = 6;
/// One fragment's payload bytes.
const FRAGMENT: u32 = 8192;
/// The client's window and its grant, in fragments: the whole payload.
const WINDOW: u32 = 8;
/// When the client's one ACK arrives: two refill intervals after the last first send, so the bucket holds
/// its burst.
const ACK_US: u64 = 8_000;
/// When the retry round of a request whose last progress was the ACK falls due.
const RETRY_AT_US: u64 = ACK_US + RETRY_US;

/// What the client's one ACK reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Receipt {
    /// START alone: the base stays at fragment 0 with an empty mask.
    StartOnly,
    /// The last fragment held and every fragment below it missing.
    LastOnly,
    /// Every fragment.
    Whole,
}

/// One frame a poll sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame {
    /// The poll's time.
    at_us: u64,
    /// The peer the frame went to.
    peer: u16,
    kind: Kind,
    index: u32,
}

/// What one episode did.
#[derive(Debug)]
struct Seen {
    /// Whether the chunk was accepted.
    delivered: bool,
    /// Every frame every poll sent, in order.
    sent: Vec<Frame>,
    /// Retry rounds the core's report counts at the end.
    retries: u64,
    /// Hole resends the core's report counts at the end.
    hole_resends: u64,
    /// ACKs the core's report counts as stale at the end.
    stale_acks: u64,
}

#[unit_fixture]
/// Runs one request for a payload of `FRAGMENTS` fragments on a core paced at `BURST` and `RATE_PER_SEC`,
/// with a tick and a poll every `STEP_US` from time 0 through `end_us`, and the client's one ACK, as
/// `receipt` says, at `ACK_US`.
fn episode(receipt: Receipt, end_us: u64) -> Seen {
    let config = ServeConfig {
        rate_per_sec: RATE_PER_SEC,
        burst: BURST,
        retry_us: RETRY_US,
        ..CONFIG
    };
    let table = RequestTable::<Request<Box<[u8]>>>::new(4, 2, 2);
    let mut core =
        Core::<Box<[u8]>>::new(config, table, 2, 128, 0, 4, &mut EngineBudget::new(1 << 20))
            .unwrap();
    let request = get(1, 0, WINDOW);
    let outcome = core.get(session(WINDOW), &request, 0);
    let GetOutcome::Read { id, .. } = outcome else {
        panic!("premise: a new GET starts a read");
    };
    core.read_started(id);
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: FRAGMENTS * FRAGMENT,
    };
    let bytes = (FRAGMENTS * FRAGMENT) as usize;
    let delivered = core.chunk(id, manifest, 0..bytes as u64, payload(bytes).into(), &[], 0);
    core.read_done(id, ReadEnd::Complete(manifest), 0);
    let mut sent = Vec::new();
    for at_us in (0..=end_us).step_by(STEP_US as usize) {
        if at_us == ACK_US {
            let mut header = match receipt {
                Receipt::StartOnly | Receipt::LastOnly => ack(&request, &manifest, 0, WINDOW),
                Receipt::Whole => ack(&request, &manifest, FRAGMENTS, WINDOW),
            };
            if receipt == Receipt::LastOnly {
                // Mask bit `i` names fragment `base + 1 + i`: the last fragment alone.
                header.offset = 1 << (FRAGMENTS - 2);
            }
            core.ack(session(WINDOW), &header, at_us);
        }
        core.tick(at_us);
        core.poll(at_us, 64, |frames| {
            frames
                .map(|out| {
                    sent.push(Frame {
                        at_us,
                        peer: out.peer.0,
                        kind: out.header.kind,
                        index: out.header.index,
                    });
                })
                .count()
        });
    }
    let report = core.report();
    drop(core);
    Seen {
        delivered,
        sent,
        retries: report.retries,
        hole_resends: report.hole_resends,
        stale_acks: report.stale_acks,
    }
}

#[unit_fixture]
/// The frames of `sent` at or after `from_us`, as time, kind and index.
fn since(sent: &[Frame], from_us: u64) -> Vec<(u64, Kind, u32)> {
    sent.iter()
        .filter(|frame| frame.at_us >= from_us)
        .map(|frame| (frame.at_us, frame.kind, frame.index))
        .collect()
}

#[unit_fixture]
/// The premises every episode shares: the chunk is accepted, every frame goes to the one peer, the ACK is
/// accepted, and the first sends are START and the first fragment from the burst and then one fragment per
/// refill interval, all before the ACK.
fn premises(seen: &Seen) {
    assert!(seen.delivered, "premise: the chunk is accepted: {seen:?}");
    assert!(
        seen.sent.iter().all(|frame| frame.peer == 0),
        "premise: every frame goes to the request's peer: {seen:?}"
    );
    assert_eq!(
        seen.stale_acks, 0,
        "premise: the core accepts the client's ACK: {seen:?}"
    );
    let first: Vec<(u64, Kind, u32)> = seen
        .sent
        .iter()
        .filter(|frame| frame.at_us < ACK_US)
        .map(|frame| (frame.at_us, frame.kind, frame.index))
        .collect();
    assert_eq!(
        first,
        [
            (0, Kind::Start, 0),
            (0, Kind::Data, 0),
            (STEP_US, Kind::Data, 1),
            (2 * STEP_US, Kind::Data, 2),
            (3 * STEP_US, Kind::Data, 3),
            (4 * STEP_US, Kind::Data, 4),
            (5 * STEP_US, Kind::Data, 5),
        ],
        "premise: the first sends take the burst and then one token per refill interval: {seen:?}"
    );
}

#[unit_fixture]
/// Every span of poll times in which the peer was sent more frames than a pacer admits, as the span's first
/// and last poll time and its frame count: more than `BURST + RATE_PER_SEC * t` for a span of `t` seconds.
fn spans_past_the_bound(sent: &[Frame]) -> Vec<(u64, u64, u64)> {
    let mut past = Vec::new();
    for (at, first) in sent.iter().enumerate() {
        for last in &sent[at..] {
            let count = sent
                .iter()
                .filter(|frame| first.at_us <= frame.at_us && frame.at_us <= last.at_us)
                .count() as u64;
            let admitted = BURST + RATE_PER_SEC * (last.at_us - first.at_us) / 1_000_000;
            let span = (first.at_us, last.at_us, count);
            if count > admitted && !past.contains(&span) {
                past.push(span);
            }
        }
    }
    past
}

/// A retry round's fragments each take a token of the peer's pacer: the poll at the retry time sends the
/// burst and each later poll one fragment, so every span of the episode stays within `burst + rate * t`.
#[test]
fn a_retry_round_sends_within_the_burst_and_the_rate() {
    let seen = episode(Receipt::StartOnly, RETRY_AT_US + 6 * STEP_US);
    premises(&seen);
    let resent = since(&seen.sent, ACK_US);
    assert_eq!(
        (seen.retries, seen.hole_resends),
        (1, 0),
        "premise: one retry round ran and no hole round: {seen:?}"
    );
    assert_eq!(
        resent
            .iter()
            .map(|frame| (frame.1, frame.2))
            .collect::<Vec<_>>(),
        (0..FRAGMENTS)
            .map(|index| (Kind::Data, index))
            .collect::<Vec<_>>(),
        "premise: the retry round resends every fragment from the base, once, and nothing else: \
         {seen:?}"
    );
    assert_eq!(
        resent.first().map(|frame| frame.0),
        Some(RETRY_AT_US),
        "premise: the round starts at the retry time: {seen:?}"
    );
    assert_eq!(
        spans_past_the_bound(&seen.sent),
        [],
        "no span of poll times, as (first, last, frames), holds more frames than burst + rate * t: \
         {seen:?}"
    );
    assert_eq!(
        resent,
        [
            (RETRY_AT_US, Kind::Data, 0),
            (RETRY_AT_US, Kind::Data, 1),
            (RETRY_AT_US + STEP_US, Kind::Data, 2),
            (RETRY_AT_US + 2 * STEP_US, Kind::Data, 3),
            (RETRY_AT_US + 3 * STEP_US, Kind::Data, 4),
            (RETRY_AT_US + 4 * STEP_US, Kind::Data, 5),
        ],
        "the poll at the retry time sends the burst and each later poll one fragment: {seen:?}"
    );
}

/// A hole round's fragments each take a token of the peer's pacer: the poll at the ACK that queues five
/// holes sends the burst and each later poll one hole, so every span of the episode stays within
/// `burst + rate * t`.
#[test]
fn a_hole_round_sends_within_the_burst_and_the_rate() {
    let seen = episode(Receipt::LastOnly, ACK_US + 5 * STEP_US);
    premises(&seen);
    let resent = since(&seen.sent, ACK_US);
    assert_eq!(
        (seen.retries, seen.hole_resends),
        (0, u64::from(FRAGMENTS - 1)),
        "premise: one hole round resent the five fragments below the held one, and no retry round \
         ran: {seen:?}"
    );
    assert_eq!(
        resent
            .iter()
            .map(|frame| (frame.1, frame.2))
            .collect::<Vec<_>>(),
        (0..FRAGMENTS - 1)
            .map(|index| (Kind::Data, index))
            .collect::<Vec<_>>(),
        "premise: the hole round resends each hole once, in order, and nothing else: {seen:?}"
    );
    assert_eq!(
        spans_past_the_bound(&seen.sent),
        [],
        "no span of poll times, as (first, last, frames), holds more frames than burst + rate * t: \
         {seen:?}"
    );
    assert_eq!(
        resent,
        [
            (ACK_US, Kind::Data, 0),
            (ACK_US, Kind::Data, 1),
            (ACK_US + STEP_US, Kind::Data, 2),
            (ACK_US + 2 * STEP_US, Kind::Data, 3),
            (ACK_US + 3 * STEP_US, Kind::Data, 4),
        ],
        "the poll at the ACK sends the burst and each later poll one hole: {seen:?}"
    );
}

/// The control without loss: the client acknowledges all six fragments, so the core sends COMPLETE, no
/// retry round and no hole round runs through the same polls, and every span stays within the bound.
#[test]
fn a_transfer_without_loss_resends_nothing_and_stays_within_the_bound() {
    let seen = episode(Receipt::Whole, RETRY_AT_US + 6 * STEP_US);
    premises(&seen);
    assert_eq!(
        (seen.retries, seen.hole_resends),
        (0, 0),
        "no retry round and no hole round runs: {seen:?}"
    );
    assert_eq!(
        since(&seen.sent, ACK_US),
        [(ACK_US, Kind::Complete, FRAGMENTS)],
        "after the ACK the core sends COMPLETE and nothing else: {seen:?}"
    );
    assert_eq!(
        spans_past_the_bound(&seen.sent),
        [],
        "no span of poll times, as (first, last, frames), holds more frames than burst + rate * t: \
         {seen:?}"
    );
}
