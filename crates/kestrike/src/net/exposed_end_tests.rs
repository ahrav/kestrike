//! An ERROR, a deadline, a cancel or exhausted retries after any fragment was handed out ends
//! the request `Incomplete`; before that, the status decides between miss, pressure and failure.
//!
//! The tests sit at the fetch core (`net::fetch_tests::Fetcher`, which pairs `FetchCore` with its request
//! namespace). One function, `end`, brings a GET of a two-fragment object to one of four exposures and then ends
//! it by one cause: the application took fragment 0 and released it, took it and still holds it, left the
//! received fragment untaken, or the owner never answered. The first two are the property's exposure (`take`
//! returned a fragment); the last two are the controls that run the same steps without it. Each run's
//! observations are read into a value, the fixtures are dropped, and only then are they checked.

use super::datagram::{HEADER_LEN, PeerId};
use super::fetch::{FetchConfig, Outcome, Releases};
use super::fetch_tests::{Fetcher, lease_of};
use super::frame::{Header, Kind, Status, encode, parse};
use super::requests::RequestTable;
use super::session::{Admitted, Caps};
use crate::storage::{Crc32c, EngineBudget};

/// The session every frame of the tests is admitted under.
const SESSION: Admitted = Admitted {
    peer: PeerId(0),
    epoch: 3,
    caps: Caps {
        slots: 8,
        window: 8,
    },
};

/// Microseconds before the first retry.
const RETRY_US: u64 = 3_000;

/// The wait of a request that its deadline ends.
const SHORT_WAIT_US: u64 = 10_000;

/// The wait of every other request, far past the time the tests run to.
const LONG_WAIT_US: u64 = 1_000_000;

/// The time the retry loop gives up at, well before `LONG_WAIT_US`.
const RETRY_LOOP_END_US: u64 = 200_000;

/// The object's fragment payload length and its total: two fragments, so the request stays owed after fragment 0.
const FRAGMENT: usize = 8192;
const TOTAL: u64 = 2 * FRAGMENT as u64;

/// What ends the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cause {
    /// An owner ERROR carrying this status.
    Error(Status),
    /// The client's wait passes.
    Deadline,
    /// The application cancels.
    Cancel,
    /// The retries run out before the deadline.
    Retries,
}

impl Cause {
    /// The status the cause ends the request with.
    fn status(self) -> Status {
        match self {
            Self::Error(status) => status,
            Self::Deadline => Status::TimedOut,
            Self::Cancel => Status::Cancelled,
            Self::Retries => Status::OwnerUnavailable,
        }
    }
}

/// How far the request got before its cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exposure {
    /// START and DATA 0 arrived, the application took fragment 0 and dropped its lease.
    TakenAndReleased,
    /// START and DATA 0 arrived, the application took fragment 0 and holds its lease past the end.
    TakenAndHeld,
    /// START and DATA 0 arrived and the application took nothing.
    Untaken,
    /// The owner sent nothing.
    Silent,
}

/// What one run observed, read after its fixtures are gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    /// Whether the client routed DATA 0 to the request; `None` when none was delivered.
    wanted: Option<bool>,
    /// The index of the fragment `take` returned; `None` when the application took nothing.
    taken: Option<u32>,
    /// The request's outcome just before its cause: `None` while it is live.
    before: Option<Outcome>,
    /// The request's outcome after its cause.
    after: Option<Outcome>,
    /// The time of the turn that ended the request.
    ended_us: u64,
}

/// A datagram of `header` and `body` as the owner's session would send it.
fn datagram(crc: Crc32c, mut header: Header, body: &[u8]) -> Vec<u8> {
    header.principal = 1;
    header.key_epoch = 1;
    header.owner_nonce = [0x0A; 16];
    header.client_nonce = [0x0C; 16];
    header.epoch = SESSION.epoch;
    header.sequence = 1;
    header.datagram_len = body.len() as u32;
    let mut out = [0u8; HEADER_LEN];
    encode(crc, &header, [body, &[]], &mut out).expect("the frames are canonical");
    let mut bytes = out.to_vec();
    bytes.extend_from_slice(body);
    bytes
}

/// One GET brought to `exposure` and ended by `cause`.
fn end(cause: Cause, exposure: Exposure) -> Seen {
    let crc = Crc32c::detect();
    let mut budget = EngineBudget::new(1 << 24);
    let pool = super::packet::test_pool(8, 2).expect("a packet pool of eight buffers");
    let releases = Releases::new(4, &mut budget).expect("a release board of four slots");
    let config = FetchConfig {
        retry_us: RETRY_US,
        // One retry for the cause that exhausts them; otherwise far more than any run spends.
        attempts: if cause == Cause::Retries { 1 } else { 50 },
        window: 8,
        boxes: 64,
    };
    let mut client = Fetcher::new(config, RequestTable::new(4, 1, 4), &releases, &mut budget)
        .expect("a fetch core within its budget");
    let wait_us = if cause == Cause::Deadline {
        SHORT_WAIT_US
    } else {
        LONG_WAIT_US
    };
    let id = client
        .fetch(SESSION, [7; 32], 0, 1 << 20, 0, wait_us)
        .expect("an admitted GET");
    let mut sent = None;
    client.poll(0, 4, |ask| {
        sent = Some(ask.header);
        true
    });
    let get = sent.expect("the GET was sent");
    assert_eq!(
        get.kind,
        Kind::Get,
        "the first frame of a request is its GET"
    );

    let mut wanted = None;
    let mut held = None;
    if exposure != Exposure::Silent {
        let start = Header {
            kind: Kind::Start,
            allocation: 9,
            total: TOTAL,
            body_len: TOTAL as u32,
            metadata_len: 0,
            count: 2,
            grant: 0,
            remaining_ms: 0,
            ..get
        };
        client.start(SESSION, &start, 0);
        let body = vec![0xD0u8; FRAGMENT];
        let data = Header {
            kind: Kind::Data,
            index: 0,
            offset: 0,
            ..start
        };
        let bytes = datagram(crc, data, &body);
        let header = parse(crc, &bytes, false)
            .expect("the DATA frame parses")
            .header();
        wanted = Some(client.wants(SESSION, &header));
        client.data(SESSION, &header, lease_of(&pool, &bytes), 0);
        if matches!(
            exposure,
            Exposure::TakenAndReleased | Exposure::TakenAndHeld
        ) {
            held = client.take(id);
        }
    }
    let taken = held.as_ref().map(|lease| lease.index());
    if exposure == Exposure::TakenAndReleased {
        held = None;
    }

    let before = client.outcome(id);
    let mut ended_us = 0;
    match cause {
        Cause::Error(status) => {
            let error = Header {
                kind: Kind::Error,
                status: status as u16,
                ..get
            };
            client.error(SESSION, &error);
        }
        Cause::Cancel => client.cancel(id),
        Cause::Deadline => {
            ended_us = SHORT_WAIT_US;
            client.tick(ended_us);
        }
        Cause::Retries => {
            // Whole client turns, a tick then a poll that sends what is due, until the request ends.
            while client.outcome(id).is_none() && ended_us < RETRY_LOOP_END_US {
                ended_us += 500;
                client.tick(ended_us);
                client.poll(ended_us, 4, |_| true);
            }
        }
    }
    let after = client.outcome(id);
    drop(held);
    drop(client);
    Seen {
        wanted,
        taken,
        before,
        after,
        ended_us,
    }
}

/// Every cause of the property, with the outcome it gives a request that exposed nothing: a miss for the two
/// statuses that say the owner holds no live object, pressure for a pressure status, failure for the rest.
const CAUSES: [(Cause, Outcome); 10] = [
    (Cause::Error(Status::Missing), Outcome::Missing),
    (Cause::Error(Status::Expired), Outcome::Missing),
    (
        Cause::Error(Status::Contended),
        Outcome::Pressure(Status::Contended),
    ),
    (
        Cause::Error(Status::StoragePressure),
        Outcome::Pressure(Status::StoragePressure),
    ),
    (
        Cause::Error(Status::DeviceError),
        Outcome::Failed(Status::DeviceError),
    ),
    (
        Cause::Error(Status::IntegrityError),
        Outcome::Failed(Status::IntegrityError),
    ),
    (
        Cause::Error(Status::Closed),
        Outcome::Failed(Status::Closed),
    ),
    (Cause::Deadline, Outcome::Failed(Status::TimedOut)),
    (Cause::Cancel, Outcome::Failed(Status::Cancelled)),
    (Cause::Retries, Outcome::Failed(Status::OwnerUnavailable)),
];

/// The premises every run shares: the request was live before its cause, and a run that exhausts its retries
/// ended before its deadline could have.
fn premises(cause: Cause, exposure: Exposure, seen: &Seen) {
    assert_eq!(
        seen.before, None,
        "premise, {cause:?} {exposure:?}: the request is live before its cause"
    );
    if cause == Cause::Retries {
        assert!(
            seen.ended_us < LONG_WAIT_US && seen.after.is_some(),
            "premise, {exposure:?}: the retries ran out before the deadline: {seen:?}"
        );
    }
}

/// A GET whose application took fragment 0, whether it released the lease or still holds it, ends
/// `Incomplete` with the cause's status by every cause: an owner ERROR that says missing, expired, pressure
/// or failure, the deadline, a cancel, and exhausted retries. It never ends `Missing`, `Pressure` or
/// `Failed`.
#[test]
fn a_get_that_handed_out_a_fragment_ends_incomplete_by_every_cause() {
    for exposure in [Exposure::TakenAndReleased, Exposure::TakenAndHeld] {
        let runs: Vec<(Cause, Seen)> = CAUSES
            .iter()
            .map(|&(cause, _)| (cause, end(cause, exposure)))
            .collect();
        for (cause, seen) in runs {
            premises(cause, exposure, &seen);
            assert_eq!(
                (seen.wanted, seen.taken),
                (Some(true), Some(0)),
                "premise, {cause:?} {exposure:?}: `take` handed fragment 0 to the application"
            );
            assert_eq!(
                seen.after,
                Some(Outcome::Incomplete(cause.status())),
                "{cause:?} {exposure:?}: an end after a fragment was handed out is Incomplete: {seen:?}"
            );
        }
    }
}

/// The controls: the same GETs ended by the same causes with nothing handed out, whether the owner was silent
/// or fragment 0 arrived and the application left it untaken, end as the status decides: `Missing`,
/// `Pressure(status)` or `Failed(status)`, never `Incomplete`. So the fragment `take` returned, and nothing
/// else in the runs above, makes the end `Incomplete`.
#[test]
fn a_get_that_handed_out_nothing_ends_as_its_status_decides() {
    for exposure in [Exposure::Untaken, Exposure::Silent] {
        let runs: Vec<(Cause, Outcome, Seen)> = CAUSES
            .iter()
            .map(|&(cause, expected)| (cause, expected, end(cause, exposure)))
            .collect();
        for (cause, expected, seen) in runs {
            premises(cause, exposure, &seen);
            let delivered = (exposure == Exposure::Untaken).then_some(true);
            assert_eq!(
                (seen.wanted, seen.taken),
                (delivered, None),
                "premise, {cause:?} {exposure:?}: nothing was handed to the application"
            );
            assert_eq!(
                seen.after,
                Some(expected),
                "{cause:?} {exposure:?}: an end with nothing handed out follows the status: {seen:?}"
            );
        }
    }
}
