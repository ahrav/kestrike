//! A held-back GET, one whose granted fragments have all arrived and await the application's release,
//! sends no retry and counts none; its only timer is its deadline.
//!
//! Each test brings a GET to the held-back state: START bound, every fragment below the grant received,
//! fragments of the manifest still owed, no lease released. It then runs `tick` and `poll` through more
//! time than the whole retry schedule (`attempts` retries with their doubling waits) and still before the
//! deadline: `deadline()` reads the request's deadline, `FetchReport::ack_retries` and `get_retries` do
//! not move, no ACK is sent and the outcome stays undecided.
//!
//! - At the deadline the request ends `TimedOut` with CANCEL `TimedOut`.
//! - The control: a release before the deadline lets the transfer go on to `Complete`.
//! - A cancel, an owner ERROR and the session's end each still end a held-back request: it reads the
//!   outcome its status names, waits on no timer, returns its untaken fragments' boxes to the pool and
//!   queues the frame its decider sends.

use crate::storage::{Crc32c, EngineBudget};

use super::datagram::{HEADER_LEN, PeerId};
use super::fetch::{Decider, FetchConfig, FetchReport, GAP_WAIT_US, Outcome, Releases};
use super::fetch_tests::{Fetcher, lease_of};
use super::frame::{Header, Kind, Status, encode};
use super::packet::PacketPool;
use super::requests::{RequestId, RequestTable};
use super::session::{Admitted, Caps};

const SESSION: Admitted = Admitted {
    peer: PeerId(0),
    epoch: 3,
    caps: Caps {
        slots: 8,
        window: 8,
    },
};

/// Three retries, 3 ms apart at first: with doubling waits the whole schedule ends within 100 ms.
const CONFIG: FetchConfig = FetchConfig {
    retry_us: 3_000,
    attempts: 3,
    window: 2,
    boxes: 8,
};

/// The request's wait and, admitted at time zero, its deadline: 10 s, a hundred times the retry schedule.
const DEADLINE_US: u64 = 10_000_000;

/// Four fragments, of which the window grants two.
const FRAGMENTS: u32 = 4;
const FRAGMENT: u64 = 8192;

fn client(releases: &Releases) -> Fetcher<'_> {
    Fetcher::new(
        CONFIG,
        RequestTable::new(4, 1, 4),
        releases,
        &mut EngineBudget::new(1 << 24),
    )
    .unwrap()
}

/// Every frame `client` sends when polled at `now_us`.
fn sent(client: &mut Fetcher<'_>, now_us: u64) -> Vec<Header> {
    let mut frames = Vec::new();
    client.poll(now_us, 8, |ask| {
        frames.push(ask.header);
        true
    });
    frames
}

/// Delivers DATA fragment `index` of `start`'s manifest as an encoded datagram in a lease of `pool`.
fn deliver<'p>(
    client: &mut Fetcher<'p>,
    pool: &'p PacketPool<'_>,
    start: &Header,
    index: u32,
    now_us: u64,
) {
    let body = vec![index as u8; FRAGMENT as usize];
    let mut header = Header {
        kind: Kind::Data,
        index,
        offset: u64::from(index) * FRAGMENT,
        ..*start
    };
    header.principal = 1;
    header.key_epoch = 1;
    header.owner_nonce = [0x0A; 16];
    header.client_nonce = [0x0C; 16];
    header.epoch = SESSION.epoch;
    header.sequence = 1;
    header.datagram_len = body.len() as u32;
    let mut out = [0u8; HEADER_LEN];
    encode(Crc32c::detect(), &header, [&body, &[]], &mut out).expect("a canonical DATA frame");
    let mut bytes = out.to_vec();
    bytes.extend_from_slice(&body);
    client.data(SESSION, &header, lease_of(pool, &bytes), now_us);
}

/// Brings a GET admitted at time zero to the held-back state: START bound, fragments 0 and 1 (the whole grant)
/// received and not taken, fragments 2 and 3 still owed, the receipt ACK sent. Returns the request, its START
/// and that ACK's `(kind, index, grant)`.
fn held_back<'p>(
    client: &mut Fetcher<'p>,
    pool: &'p PacketPool<'_>,
) -> (RequestId, Header, Vec<(Kind, u32, u32)>) {
    let id = client
        .fetch(SESSION, [7; 32], 0, 1 << 20, 0, DEADLINE_US)
        .unwrap();
    let get = sent(client, 0).pop().expect("the GET");
    let total = u64::from(FRAGMENTS) * FRAGMENT;
    let start = Header {
        kind: Kind::Start,
        allocation: 9,
        total,
        body_len: total as u32,
        metadata_len: 0,
        count: FRAGMENTS,
        grant: 0,
        remaining_ms: 0,
        ..get
    };
    client.start(SESSION, &start, 0);
    deliver(client, pool, &start, 0, 0);
    deliver(client, pool, &start, 1, 0);
    let acks = sent(client, 0)
        .iter()
        .map(|ack| (ack.kind, ack.index, ack.grant))
        .collect();
    (id, start, acks)
}

/// What the client shows over a stretch of time while the request is held back.
#[derive(Debug, PartialEq, Eq)]
struct Waited {
    /// Frames sent by any poll.
    frames: usize,
    /// Timestamps at which `deadline()` read something other than the request's deadline.
    other_timers: Vec<(u64, Option<u64>)>,
    /// Timestamps at which the outcome was decided, with it.
    decided: Vec<(u64, Outcome)>,
    /// Timestamps at which a frame was due.
    due: Vec<u64>,
    retries: (u64, u64, u64),
}

fn retries(report: &FetchReport) -> (u64, u64, u64) {
    (report.get_retries, report.ack_retries, report.gap_acks)
}

/// Ticks and polls every half millisecond through the first 200 ms, which holds the whole retry schedule
/// twice over, then every quarter second up to `until_us`.
fn wait(client: &mut Fetcher<'_>, id: RequestId, until_us: u64) -> Waited {
    let mut waited = Waited {
        frames: 0,
        other_timers: Vec::new(),
        decided: Vec::new(),
        due: Vec::new(),
        retries: (0, 0, 0),
    };
    let fine = (1..=400).map(|step| step * 500);
    let coarse = (1..).map(|step| 200_000 + step * 250_000);
    for now in fine
        .chain(coarse)
        .take_while(|now| *now < until_us)
        .chain([until_us])
    {
        client.tick(now);
        waited.frames += sent(client, now).len();
        let timer = client.deadline();
        if timer != Some(DEADLINE_US) {
            waited.other_timers.push((now, timer));
        }
        if let Some(outcome) = client.outcome(id) {
            waited.decided.push((now, outcome));
        }
        if client.due() {
            waited.due.push(now);
        }
    }
    waited.retries = retries(&client.report());
    waited
}

const QUIET: Waited = Waited {
    frames: 0,
    other_timers: Vec::new(),
    decided: Vec::new(),
    due: Vec::new(),
    retries: (0, 0, 0),
};

/// a held-back GET acts next at its deadline alone. Through the whole retry schedule and on to the
/// microsecond before the deadline, no tick counts a GET retry, an ACK retry or a gap ACK, no poll sends a
/// frame, `deadline()` reads the request's deadline and the outcome stays undecided. The tick at the deadline
/// ends the request `TimedOut`, decided by the wait, and the next poll sends CANCEL `TimedOut`.
#[test]
fn a_held_back_get_spends_no_retry_and_ends_only_at_its_deadline() {
    let pool = super::packet::test_pool(8, 2).unwrap();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut client = client(&releases);
    let (id, _, acks) = held_back(&mut client, &pool);
    let before = (
        retries(&client.report()),
        client.deadline(),
        client.outcome(id),
    );
    let waited = wait(&mut client, id, DEADLINE_US - 1);
    client.tick(DEADLINE_US);
    let outcome = client.outcome(id);
    let decided_by = client
        .core
        .terminal(&client.requests, id)
        .map(|terminal| (terminal.decided_by, terminal.decided_us));
    let cancel: Vec<(Kind, u16)> = sent(&mut client, DEADLINE_US)
        .iter()
        .map(|frame| (frame.kind, frame.status))
        .collect();
    let after = retries(&client.report());
    drop(client);

    assert_eq!(
        (acks, before),
        (
            vec![(Kind::Ack, 2, 2)],
            ((0, 0, 0), Some(DEADLINE_US), None)
        ),
        "premise: the request is held back, its whole grant received and acknowledged"
    );
    assert_eq!(
        waited, QUIET,
        "a held-back GET sends and counts nothing before its deadline"
    );
    assert_eq!(
        (outcome, decided_by, cancel, after),
        (
            Some(Outcome::Failed(Status::TimedOut)),
            Some((Decider::Wait, DEADLINE_US)),
            vec![(Kind::Cancel, Status::TimedOut as u16)],
            (0, 0, 0)
        ),
        "the deadline, and nothing before it, ends the held-back GET"
    );
}

/// The control, with no wait to the deadline: the same held-back wait through the retry
/// schedule and half the request's time spends nothing, then the application releases both fragments, the next
/// poll grants the rest, and the transfer goes on to `Complete`.
#[test]
fn a_release_before_the_deadline_lets_the_held_back_get_complete() {
    let pool = super::packet::test_pool(8, 2).unwrap();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut client = client(&releases);
    let (id, start, acks) = held_back(&mut client, &pool);
    let release_at = DEADLINE_US / 2;
    let waited = wait(&mut client, id, release_at);
    let taken = [client.take(id).is_some(), client.take(id).is_some()];
    let grant: Vec<(Kind, u32, u32)> = sent(&mut client, release_at)
        .iter()
        .map(|ack| (ack.kind, ack.index, ack.grant))
        .collect();
    deliver(&mut client, &pool, &start, 2, release_at);
    deliver(&mut client, &pool, &start, 3, release_at);
    let rest = [client.take(id).is_some(), client.take(id).is_some()];
    let at_once = sent(&mut client, release_at).len();
    client.tick(release_at + GAP_WAIT_US);
    let receipt: Vec<(Kind, u32)> = sent(&mut client, release_at + GAP_WAIT_US)
        .iter()
        .map(|ack| (ack.kind, ack.index))
        .collect();
    client.complete(
        SESSION,
        &Header {
            kind: Kind::Complete,
            index: FRAGMENTS,
            ..start
        },
    );
    let outcome = client.outcome(id);
    let decided_by = client
        .core
        .terminal(&client.requests, id)
        .map(|terminal| terminal.decided_by);
    let spent = retries(&client.report());
    drop(client);

    assert_eq!(
        acks,
        [(Kind::Ack, 2, 2)],
        "premise: the request is held back"
    );
    assert_eq!(
        waited, QUIET,
        "a held-back GET sends and counts nothing before its release"
    );
    assert_eq!(
        (taken, grant, rest, at_once, receipt),
        (
            [true, true],
            vec![(Kind::Ack, 2, 4)],
            [true, true],
            0,
            vec![(Kind::Ack, 4)]
        ),
        "the release grants the owed fragments, they arrive, and the final ACK leaves one gap wait later"
    );
    assert_eq!(
        (outcome, decided_by, spent),
        (Some(Outcome::Complete), Some(Decider::Owner), (0, 0, 0)),
        "the released transfer completes without a retry"
    );
}

/// A cancel, an owner ERROR and the session's end each still end a held-back request
/// before its deadline, after the same quiet wait through the retry schedule. Each ending decides the
/// outcome its status names with nothing handed out, leaves no timer, returns the two untaken fragments'
/// boxes to the pool at once, and queues the one frame its decider sends: CANCEL `Cancelled` for the
/// cancel, nothing for the owner ERROR and the session's end.
#[test]
fn a_cancel_an_owner_error_and_the_session_end_still_end_a_held_back_get() {
    let pool = super::packet::test_pool(8, 2).unwrap();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut verdicts = Vec::new();
    for (ending, decider, status, cancel) in [
        (
            "cancel",
            Decider::Cancel,
            Status::Cancelled,
            vec![(Kind::Cancel, Status::Cancelled as u16)],
        ),
        ("owner error", Decider::Owner, Status::DeviceError, vec![]),
        (
            "session end",
            Decider::Session,
            Status::SessionMismatch,
            vec![],
        ),
    ] {
        let mut client = client(&releases);
        let (id, start, acks) = held_back(&mut client, &pool);
        let waited = wait(&mut client, id, 1_000_000);
        let free_before = pool.report().free;
        match decider {
            Decider::Cancel => client.cancel(id),
            Decider::Owner => client.error(
                SESSION,
                &Header {
                    kind: Kind::Error,
                    status: Status::DeviceError as u16,
                    ..start
                },
            ),
            _ => client.end_session(SESSION.epoch, Status::SessionMismatch),
        }
        let decided = client
            .core
            .terminal(&client.requests, id)
            .map(|terminal| terminal.decided_by);
        let outcome = client.outcome(id);
        let timer = client.deadline();
        let free = pool.report().free;
        let frames: Vec<(Kind, u16)> = sent(&mut client, 1_000_000)
            .iter()
            .map(|frame| (frame.kind, frame.status))
            .collect();
        let spent = retries(&client.report());
        let read = (
            (acks, waited, free_before),
            (decided, outcome, timer, free),
            (frames, spent),
        );
        let expected = (
            (vec![(Kind::Ack, 2, 2)], QUIET, 6),
            (Some(decider), Some(Outcome::Failed(status)), None, 8),
            (cancel, (0, 0, 0)),
        );
        if read != expected {
            verdicts.push(format!("{ending}: read {read:?}, expected {expected:?}"));
        }
    }
    assert!(verdicts.is_empty(), "{verdicts:#?}");
}
