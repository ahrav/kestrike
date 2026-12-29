//! The client resends its bootstrap frame after `bootstrap_retry_us`, at most
//! `bootstrap_attempts` times per opening, so an absent owner ends the opening with `SessionState::Failed`.
//!
//! The scenario opens one session per transport and polls once per `bootstrap_retry_us`, from the first send
//! until two retry intervals past the last resend. The number of polls is fixed, so a client whose opening
//! never ends still returns and the comparison of its turns judges it. One microsecond before each of those
//! polls after the first it polls once more: that poll sends nothing and leaves the state, the count and the
//! deadline as the poll before it left them, so a resend and the opening's end each wait for the due time.

use crate::storage::EngineBudget;

use super::auth::KeyEntry;
use super::client::{Client, ClientConfig, ClientMemory, SessionState};
use super::datagram::{DatagramError, Datagrams, Outgoing, Received};
use super::fetch::{FetchConfig, Releases};
use super::packet::{PacketLease, PacketPool};
use super::requests::RequestTable;
use super::session::Caps;
use super::upload::UploadConfig;

const PRINCIPAL: u32 = 0x0000_0C11;
const KEY: [u8; 32] = [0x6B; 32];
const RETRY_US: u64 = 5_000;
const ATTEMPTS: u32 = 4;
/// The first send and every resend the opening is allowed.
const SENDS: u64 = ATTEMPTS as u64 + 1;
/// One poll per send, the poll that finds the resends spent, and one more retry interval past it.
const POLLS: u64 = SENDS + 2;
const ERRNO: i32 = libc::ENETUNREACH;

const CONFIG: ClientConfig = ClientConfig {
    endpoint: 0x00E1_0001,
    principal: PRINCIPAL,
    caps: Caps {
        slots: 8,
        window: 8,
    },
    fetch: FetchConfig {
        retry_us: 3_000,
        attempts: 20,
        window: 8,
        boxes: 24,
    },
    upload: UploadConfig {
        retry_us: 3_000,
        attempts: 20,
    },
    bootstrap_retry_us: RETRY_US,
    bootstrap_attempts: ATTEMPTS,
    batch: 8,
};

/// What a transport does with a send. Neither transport ever delivers a datagram.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    /// Every send fails with `ERRNO`.
    Failing,
    /// Every send is taken and no reply arrives: an absent owner.
    Absent,
}

impl Datagrams<'_> for Link {
    fn receive<'p>(
        &mut self,
        _: &'p PacketPool<'p>,
        _: &mut [Option<PacketLease<'p>>],
        _: &mut [Received],
    ) -> Result<usize, DatagramError> {
        Ok(0)
    }

    fn rx_ring(&self) -> u32 {
        0
    }

    fn rx_drawn(&self) -> u64 {
        0
    }

    fn reclaim(&mut self) {}

    fn send(&mut self, batch: &[Outgoing<'_, '_>]) -> Result<usize, DatagramError> {
        match self {
            Self::Failing => Err(DatagramError::Failed { code: Some(ERRNO) }),
            Self::Absent => Ok(batch.len()),
        }
    }
}

/// What one poll left behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Turn {
    state: SessionState,
    /// Bootstrap frames the client counts as sent so far.
    counted: u64,
    /// Frames the transport took this poll.
    taken: u32,
    failed: Option<Option<i32>>,
    blocked: bool,
    /// `Client::next_deadline_us` after the poll.
    deadline_us: Option<u64>,
}

/// Opens one session over `link` and polls it `POLLS` times, one retry interval apart, and once more one
/// microsecond before each of those polls after the first. Returns the state right after `Client::session`, what
/// each poll on a retry interval left, and what each poll one microsecond early left. The client and its pool are
/// gone before the caller asserts.
fn opening(link: Link) -> (SessionState, Vec<Turn>, Vec<Turn>) {
    let pool = super::packet::test_pool(40, 8).unwrap();
    let releases = Releases::new(8, &mut EngineBudget::new(1 << 20)).unwrap();
    let memory = ClientMemory {
        receive: &pool,
        releases: &releases,
        requests: RequestTable::new(8, 1, 8),
        sources: Box::default(),
        routes: super::client_tests::routes(),
    };
    let keys = [KeyEntry {
        principal: PRINCIPAL,
        key: &KEY,
    }];
    let mut client = Client::initialize(
        CONFIG,
        memory,
        link,
        &keys,
        1,
        &mut EngineBudget::new(1 << 24),
    )
    .unwrap();
    client.session(0);
    let opened = client.state();
    let mut poll_at = |now_us: u64| {
        let report = client.poll(now_us);
        Turn {
            state: client.state(),
            counted: client.bootstrap_sent(),
            taken: report.sent,
            failed: report.failed,
            blocked: report.blocked,
            deadline_us: client.next_deadline_us(),
        }
    };
    let (mut turns, mut early) = (Vec::new(), Vec::new());
    for poll in 0..POLLS {
        if poll >= 1 {
            early.push(poll_at(poll * RETRY_US - 1));
        }
        turns.push(poll_at(poll * RETRY_US));
    }
    (opened, turns, early)
}

/// The turns the resend bound allows a transport: one send per retry interval while the opening has resends, each
/// leaving the state `Opening`, reporting `taken` and `failed` and naming the next retry interval as its deadline,
/// then `Failed` with no further send and no deadline.
fn expected(taken: u32, failed: Option<Option<i32>>) -> Vec<Turn> {
    (0..POLLS)
        .map(|poll| {
            if poll < SENDS {
                Turn {
                    state: SessionState::Opening,
                    counted: poll + 1,
                    taken,
                    failed,
                    blocked: false,
                    deadline_us: Some((poll + 1) * RETRY_US),
                }
            } else {
                Turn {
                    state: SessionState::Failed,
                    counted: SENDS,
                    taken: 0,
                    failed: None,
                    blocked: false,
                    deadline_us: None,
                }
            }
        })
        .collect()
}

/// The turns of the polls one microsecond before each poll of `turns` after the first: each is the turn before it
/// with nothing sent, since no timer is due before the deadline that turn named.
fn expected_early(turns: &[Turn]) -> Vec<Turn> {
    turns[..turns.len() - 1]
        .iter()
        .map(|turn| Turn {
            taken: 0,
            failed: None,
            blocked: false,
            ..*turn
        })
        .collect()
}

/// A transport that fails every send spends the opening's resends: each of the first send and the
/// `bootstrap_attempts` resends reports the failure, leaves the state `Opening` and names the next retry interval
/// as the deadline, and the next poll one retry interval later ends the opening `Failed`. A poll one microsecond
/// before a retry interval sends nothing and ends nothing.
#[test]
fn a_failing_transport_spends_the_resends_and_ends_failed() {
    let (opened, turns, early) = opening(Link::Failing);
    assert_eq!(opened, SessionState::Opening, "premise: the session opens");
    let expected = expected(0, Some(Some(ERRNO)));
    assert_eq!(
        turns, expected,
        "each failed send spends one resend, reports the failure and sets the next send one retry interval later"
    );
    assert_eq!(
        early,
        expected_early(&expected),
        "a poll one microsecond before a due time sends nothing after a failed send and leaves the opening as it was"
    );
}

/// The control without the fault: a transport that takes every send and delivers no reply, an absent owner,
/// ends `Failed` after the same number of sends on the same schedule.
#[test]
fn an_absent_owner_ends_failed_after_the_same_sends() {
    let (opened, turns, early) = opening(Link::Absent);
    assert_eq!(opened, SessionState::Opening, "premise: the session opens");
    let expected = expected(1, None);
    assert_eq!(
        turns, expected,
        "an absent owner ends the opening Failed once the resends are spent"
    );
    assert_eq!(
        early,
        expected_early(&expected),
        "a poll one microsecond before a due time sends nothing and leaves the opening as it was"
    );
}
