//! A GET whose timer is the last timestamp, `u64::MAX`.
//!
//! A GET admitted within one retry interval of the last timestamp, with a wait that reaches it, has its
//! deadline and its retry both at `u64::MAX`. `FetchCore::deadline` then reports `Some(u64::MAX)`, the GET is
//! still undecided after a scan at `u64::MAX - 1`, and the scan at `u64::MAX` decides it `Failed(TimedOut)`.
//! A core with no request reports no deadline at the same times, and the timer index holds `u64::MAX` as a
//! timer apart from no timer.

use crate::storage::EngineBudget;

use super::datagram::PeerId;
use super::fetch::{FetchConfig, Outcome, Releases};
use super::fetch_tests::Fetcher;
use super::frame::{Kind, Status};
use super::requests::{RequestId, RequestTable};
use super::session::{Admitted, Caps};
use super::slot_index::Timers;

const SESSION: Admitted = Admitted {
    peer: PeerId(0),
    epoch: 3,
    caps: Caps {
        slots: 8,
        window: 8,
    },
};

const CONFIG: FetchConfig = FetchConfig {
    retry_us: 3_000,
    attempts: 50,
    window: 8,
    boxes: 64,
};

/// The GET's wait: longer than one retry interval, so the retry comes first at ordinary times.
const WAIT_US: u64 = 10_000;

/// Which of the two timer scans of a client's turn advances the core: `Client::poll` runs `expire` before its
/// receive batch and `tick` after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scan {
    Expire,
    Tick,
}

#[unit_fixture]
fn advance(client: &mut Fetcher<'_>, scan: Scan, now_us: u64) {
    match scan {
        Scan::Expire => client.core.expire(&mut client.requests, now_us),
        Scan::Tick => client.tick(now_us),
    }
}

/// The frames one `poll` at `now_us` hands out, as kind and status.
fn sent(client: &mut Fetcher<'_>, now_us: u64) -> Vec<(Kind, u16)> {
    let mut frames = Vec::new();
    client.poll(now_us, 8, |ask| {
        frames.push((ask.header.kind, ask.header.status));
        true
    });
    frames
}

/// What one GET showed around its deadline.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// The core's deadline with no request, before and after scans at the two times the GET is later scanned at.
    idle: [Option<u64>; 2],
    /// The frames of the poll that follows the admission.
    opening: Vec<(Kind, u16)>,
    /// The core's deadline once the GET went out.
    armed: Option<u64>,
    /// The outcome and the core's deadline after the scan one microsecond before the GET's deadline.
    before: (Option<Outcome>, Option<u64>),
    /// The outcome and the core's deadline after the scan at the GET's deadline.
    at: (Option<Outcome>, Option<u64>),
    /// The frames of the poll that follows the scan at the deadline.
    closing: Vec<(Kind, u16)>,
}

#[unit_fixture]
/// Admits one GET at `admitted_us` with a wait of [`WAIT_US`], sends it, and scans one microsecond before its
/// deadline `deadline_us` and then at it.
fn one_get(scan: Scan, admitted_us: u64, deadline_us: u64) -> Seen {
    let mut budget = EngineBudget::new(1 << 26);
    let releases = Releases::new(2, &mut budget).unwrap();
    let mut client =
        Fetcher::new(CONFIG, RequestTable::new(2, 1, 2), &releases, &mut budget).unwrap();
    let mut idle = [client.deadline(), None];
    advance(&mut client, scan, deadline_us - 1);
    advance(&mut client, scan, deadline_us);
    idle[1] = client.deadline();
    let id: RequestId = client
        .fetch(SESSION, [7; 32], 0, 1 << 20, admitted_us, WAIT_US)
        .unwrap();
    let opening = sent(&mut client, admitted_us);
    let armed = client.deadline();
    advance(&mut client, scan, deadline_us - 1);
    let before = (client.outcome(id), client.deadline());
    advance(&mut client, scan, deadline_us);
    let at = (client.outcome(id), client.deadline());
    let closing = sent(&mut client, deadline_us);
    Seen {
        idle,
        opening,
        armed,
        before,
        at,
        closing,
    }
}

#[unit_fixture]
/// What is required of a GET whose next timer, once the GET went out, is `timer_us`: the core reports that
/// timer, the GET is undecided one microsecond before its deadline and ended `TimedOut` by the scan at it, with
/// its CANCEL `TimedOut` queued and no timer left. The test computes `timer_us` from the admission time, the
/// wait and the retry interval.
fn required(timer_us: u64) -> Seen {
    Seen {
        idle: [None, None],
        opening: vec![(Kind::Get, 0)],
        armed: Some(timer_us),
        before: (None, Some(timer_us)),
        at: (Some(Outcome::Failed(Status::TimedOut)), None),
        closing: vec![(Kind::Cancel, Status::TimedOut as u16)],
    }
}

/// Each slot carries a timer or none, its presence kept apart from its value, so every `u64` is a
/// timer. A GET admitted 1 ms before the last timestamp with a 10 ms wait has its deadline and its 3 ms retry
/// both at `u64::MAX`. The core reports `Some(u64::MAX)` as its deadline, the scan at `u64::MAX - 1` leaves the
/// GET undecided, and the scan at `u64::MAX` ends it `Failed(TimedOut)`, through `tick` and through `expire`. A
/// core with no request reports no deadline at the same times.
#[test]
fn a_get_whose_timer_is_the_last_timestamp_is_ended_by_the_scan_at_it() {
    let admitted_us = u64::MAX - 1_000;
    assert_eq!(admitted_us.saturating_add(WAIT_US), u64::MAX);
    assert_eq!(admitted_us.saturating_add(CONFIG.retry_us), u64::MAX);
    for scan in [Scan::Tick, Scan::Expire] {
        assert_eq!(
            one_get(scan, admitted_us, u64::MAX),
            required(u64::MAX),
            "{scan:?}"
        );
    }
}

/// The counterpart at ordinary times: the same steps on a GET admitted at 1 ms, whose deadline is 11 ms and whose
/// first retry is due at 4 ms, end it at its deadline the same way. The scan is `expire`, which runs no retry,
/// so the core keeps reporting the retry time until the deadline ends the GET.
#[test]
fn a_get_at_ordinary_times_is_ended_by_the_scan_at_its_deadline() {
    let admitted_us = 1_000;
    let deadline_us = admitted_us + WAIT_US;
    let retry_us = admitted_us + CONFIG.retry_us;
    assert_eq!(
        one_get(Scan::Expire, admitted_us, deadline_us),
        required(retry_us)
    );
}

/// The timer index itself. A slot given the timer `u64::MAX` carries a timer: the index counts it in
/// its floor and its least timer, finds it due at `u64::MAX` and not before, and the slots beside it carry
/// none. Taking the timer away leaves an index that carries none.
#[test]
fn the_index_holds_u64_max_as_a_timer_apart_from_no_timer() {
    let mut timers = Timers::new(4);
    let read = |timers: &Timers| {
        (
            [timers.get(0), timers.get(1), timers.get(2), timers.get(3)],
            timers.floor(),
            timers.least(4),
            timers.next_due(0, 4, u64::MAX - 1),
            timers.next_due(0, 4, u64::MAX),
        )
    };
    let empty = ([None; 4], None, None, None, None);
    assert_eq!(read(&timers), empty);
    timers.set(2, Some(u64::MAX));
    assert_eq!(
        read(&timers),
        (
            [None, None, Some(u64::MAX), None],
            Some(u64::MAX),
            Some(u64::MAX),
            None,
            Some(2)
        )
    );
    timers.set(1, Some(u64::MAX - 1));
    assert_eq!(
        read(&timers),
        (
            [None, Some(u64::MAX - 1), Some(u64::MAX), None],
            Some(u64::MAX - 1),
            Some(u64::MAX - 1),
            Some(1),
            Some(1)
        )
    );
    assert_eq!(timers.next_due(2, 4, u64::MAX), Some(2));
    timers.set(1, None);
    timers.set(2, None);
    assert_eq!(read(&timers), empty);
}
