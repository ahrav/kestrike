//! A turn of the owner that a recovery of its port held, over the composed endpoint of `composed_tests`.
//!
//! The owner's caller reads a turn's time and then calls `Owner::poll`, whose first act is the transport's
//! `reclaim`. A reset the port announces is recovered inside that call: the stop, the function reset, the
//! re-initialization and the start hold the polling thread, and the restarted device receives before the
//! start call returns. A turn that went on behind that reclaim would judge what the device took at the time
//! read before the hold: a GET frame names the wait its client has left, so a request admitted then gets a
//! deadline that lies earlier than the client's by the hold, a resent GET tightens its request's deadline by
//! as much, and the next turn, whose time follows the hold, ends the request `TimedOut` where the wait left is
//! shorter than the hold. So the owner's turn ends behind a reclaim that restarted the device, and its next
//! turn takes what the device received, at a time read behind the hold. A turn ends so only where the turn
//! before it did not: the second such turn in a row goes on at the time its caller read, so a port that
//! announces a reset at every service leaves the owner every second turn for its stages.
//!
//! The mock port's recovery takes no time and keeps the frames it was handed, so each history lays the hold
//! ahead of the owner's turn: the client lives through the hold with the owner taking no turn and every
//! datagram toward it lost, its next GET frame reaches the port, and the owner then takes one turn whose
//! reclaim recovers the port while that frame waits at the port.
//!
//! - `a_get_taken_in_the_turn_a_recovery_held_keeps_the_wait_it_named`: the client asks inside the hold, and
//!   the owner's turn runs at the time read before the hold, as its caller passes it. The GET names more than
//!   100 ms of wait and its owner is healthy behind the hold, so it completes with the object's exact bytes.
//! - `a_get_admitted_ahead_of_the_hold_is_not_cut_by_its_own_resend`: the owner admitted the GET ahead of the
//!   hold with 400 ms of wait and its first read was in flight; the read returns inside the 300 ms hold. The
//!   client's resend behind the hold names the 91 ms it has left, and the GET completes exact inside them.
//! - `the_same_gets_complete_where_the_turn_runs_at_the_time_behind_the_hold`: the comparison. Both histories
//!   with the owner's turn at the time behind the hold.
//! - `a_turn_ends_behind_a_recovery_only_where_the_turn_before_it_did_not`: the port announces a reset at the
//!   service of three turns in a row, and each recovery leaves the link up. The first turn and the third end
//!   behind their recoveries; the second receives and ticks.
//! - `a_turn_whose_recovery_closed_the_port_takes_no_frame_at_the_time_before_the_hold`: the port's recovery
//!   leaves the link down or lost, so the owner's turn goes on at the time read before the hold. Its receive
//!   returns the transport closed ahead of the port's ring, and the GET frame at the port is not taken.
//!
//! Each run decides what it saw into a value, lets its fixtures go, and asserts afterwards.

use crate::native::Link;
use crate::native::mock::MockPort;
use crate::storage::owner_fixture::storage;

use super::composed_tests::composed;
use super::fetch::Outcome;
use super::frame::Status;
use super::owner_tests::{collect, key, payload};

/// Turns of 100 µs the recovery holds the owner's turn: 300 ms.
const HELD: u64 = 3_000;
/// The turn of the hold at which a client that asks inside it asks: 232 ms in, so the fifth resend of its GET,
/// 69 ms behind the ask under the fixture's 3 ms retry interval, is the first frame behind the hold.
const ASKED: u64 = 2_320;
/// The wait of a GET asked inside the hold: 200 ms, of which more than 100 ms are left behind the hold.
const WAIT_INSIDE_US: u64 = 200_000;
/// The wait of a GET admitted ahead of the hold: 400 ms, which outlasts the hold by about 100 ms.
const WAIT_AHEAD_US: u64 = 400_000;
/// Turns a healthy owner, client and device are given: for a read to be submitted, for the next GET frame to
/// reach the port behind the hold, the fixture's longest retry interval being 24 ms, and for a GET to end.
const HEALTHY: u64 = 400;

/// When the client asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// Inside the hold: the owner first hears of the GET behind it.
    Inside,
    /// Ahead of the hold: the owner admitted the GET, and its first read is in flight through the hold.
    Ahead,
}

/// What one history showed.
#[derive(Debug)]
struct Seen {
    /// The link, and the recoveries the owner's transport started and completed, behind the owner's turn.
    recovered: (Link, u64, u64),
    /// Whether a frame of the client waited at the port when the owner's turn began.
    waiting: bool,
    /// GETs the owner ended `TimedOut`.
    timed_out: u64,
    /// Microseconds of the GET's wait left when the client held its outcome.
    left_us: u64,
    outcome: Option<Outcome>,
    /// Whether the bytes the client took are the object's.
    exact: bool,
}

/// A quiet owner whose port announces a reset; the hold of its recovery; the client's next GET frame at the
/// restarted port; then the owner's turn, at the time read before the hold where `stale`, else at the time
/// behind it; then healthy turns to the GET's end. The client asks as `ask` says.
fn get_across_a_held_turn(ask: Ask, stale: bool) -> Seen {
    let storage = storage(8);
    let object = payload(40_000, 41);
    let mut c = composed(&storage, &[(key(1), 0, &object)], |_| {});
    c.turns(20);
    let before = c.owner.transport().report();
    let (id, asked_us, wait_us, read_us) = match ask {
        Ask::Inside => {
            // The time the owner's caller reads for the turn whose reclaim recovers the port.
            let read_us = c.turn * 100;
            c.port().reset = true;
            c.owner_held(ASKED, false);
            let asked_us = c.turn * 100;
            let id = c
                .client
                .get(key(1), 0, 1 << 20, asked_us, WAIT_INSIDE_US)
                .expect("premise: the client's session admits the GET");
            c.owner_held(HELD - ASKED, false);
            (id, asked_us, WAIT_INSIDE_US, read_us)
        }
        Ask::Ahead => {
            c.arm_read_hold(0);
            let asked_us = c.turn * 100;
            let id = c
                .client
                .get(key(1), 0, 1 << 20, asked_us, WAIT_AHEAD_US)
                .expect("premise: the client's session admits the GET");
            c.turns_until(HEALTHY, |c| c.held_read().is_some());
            let token = c
                .held_read()
                .expect("premise: the owner admitted the GET and the device holds its first read");
            let read_us = c.turn * 100;
            c.port().reset = true;
            c.owner_held(HELD, false);
            // The storage device finishes the read inside the hold.
            c.control.release(token);
            (id, asked_us, WAIT_AHEAD_US, read_us)
        }
    };
    for _ in 0..HEALTHY {
        if !c.port().arriving.is_empty() {
            break;
        }
        c.owner_held(1, true);
    }
    let waiting = !c.port().arriving.is_empty();
    let now_us = if stale { read_us } else { c.turn * 100 };
    c.owner_turn_at(now_us);
    let report = c.owner.transport().report();
    let recovered = (
        c.owner.transport().link(),
        report.resets - before.resets,
        report.recoveries - before.recoveries,
    );
    let mut bytes = Vec::new();
    for _ in 0..HEALTHY {
        collect(&mut c.client, id, &mut bytes);
        if c.client.outcome(id).is_some() {
            break;
        }
        c.turn();
    }
    collect(&mut c.client, id, &mut bytes);
    let seen = Seen {
        recovered,
        waiting,
        timed_out: c.owner.serve_report().errors_of(Status::TimedOut),
        left_us: (asked_us + wait_us).saturating_sub(c.turn * 100),
        outcome: c.client.outcome(id),
        exact: bytes == object,
    };
    drop(c);
    drop(storage);
    seen
}

/// Asserts what every history rests on: one recovery in place inside the owner's turn, a frame of the client
/// at the port when that turn began, and an outcome while more than `left_us` of the GET's wait were left.
fn assert_premises(seen: &Seen, left_us: u64) {
    assert_eq!(
        seen.recovered,
        (Link::Up, 1, 1),
        "premise: the owner's turn recovered its port in place, once: {seen:?}"
    );
    assert!(
        seen.waiting,
        "premise: a GET frame of the client reached the port behind the hold: {seen:?}"
    );
    assert!(
        seen.left_us > left_us,
        "premise: the GET ended with more than {left_us} us of its wait left: {seen:?}"
    );
}

/// Asserts that the GET completed exact and that the owner ended no GET `TimedOut`.
fn assert_complete(seen: &Seen) {
    assert_eq!(
        (seen.outcome, seen.timed_out),
        (Some(Outcome::Complete), 0),
        "a GET with wait left and a healthy owner behind the hold completes: {seen:?}"
    );
    assert!(seen.exact, "the GET read back exact: {seen:?}");
}

/// The client asks inside the hold, and the owner's turn runs at the time its caller read before the recovery
/// held it. The GET frame the restarted port took names more than 100 ms of wait, and the owner is healthy
/// behind the hold: the GET completes exact, and the owner ends no GET `TimedOut`.
#[test]
fn a_get_taken_in_the_turn_a_recovery_held_keeps_the_wait_it_named() {
    let seen = get_across_a_held_turn(Ask::Inside, true);
    assert_premises(&seen, 100_000);
    assert_complete(&seen);
}

/// The owner admitted the GET ahead of the hold, and its first read returns inside the hold. The client's
/// resend behind the hold names the wait it has left, which the hold did not spend: the GET completes exact.
#[test]
fn a_get_admitted_ahead_of_the_hold_is_not_cut_by_its_own_resend() {
    let seen = get_across_a_held_turn(Ask::Ahead, true);
    assert_premises(&seen, 50_000);
    assert_complete(&seen);
}

/// The comparison: both histories with the owner's turn at the time behind the hold. Each GET completes exact.
#[test]
fn the_same_gets_complete_where_the_turn_runs_at_the_time_behind_the_hold() {
    let inside = get_across_a_held_turn(Ask::Inside, false);
    assert_premises(&inside, 100_000);
    assert_complete(&inside);
    let ahead = get_across_a_held_turn(Ask::Ahead, false);
    assert_premises(&ahead, 50_000);
    assert_complete(&ahead);
}

/// The port announces a reset at the service of three turns in a row, and each recovery leaves the link up. A
/// turn ends behind its recovery only where the turn before it did not end so: the first turn receives no batch
/// and ticks nothing, the second receives and ticks, and the third ends behind its recovery as the first did.
/// So of any two turns in a row one runs the owner's stages, whatever the port announces.
#[test]
fn a_turn_ends_behind_a_recovery_only_where_the_turn_before_it_did_not() {
    let storage = storage(8);
    let mut c = composed(&storage, &[], |_| {});
    c.turns(20);
    let quiet = c.owner.turn_stages();
    let before = c.owner.transport().report();
    // The receive batches and the storage ticks each of the three turns ran.
    let mut stages = [(0, 0); 3];
    for ran in &mut stages {
        c.port().reset = true;
        c.turn();
        *ran = c.owner.turn_stages();
    }
    let report = c.owner.transport().report();
    let recovered = (
        c.owner.transport().link(),
        report.resets - before.resets,
        report.recoveries - before.recoveries,
    );
    drop(c);
    drop(storage);
    assert_eq!(
        quiet,
        (1, 1),
        "premise: a turn that recovers nothing receives one batch and ticks its storage once"
    );
    assert_eq!(
        recovered,
        (Link::Up, 3, 3),
        "premise: each of the three turns recovered its port in place"
    );
    assert_eq!(
        stages,
        [(0, 0), (1, 1), (0, 0)],
        "the receive batches and storage ticks of three turns in a row that each recovered the port: the \
         first ends behind its recovery, the second goes on, and the third ends as the first did"
    );
}

/// What the owner's turn showed whose recovery closed its port.
#[derive(Debug)]
struct ClosedTurn {
    /// The link, and the recoveries the owner's transport started and completed, behind the owner's turn.
    recovered: (Link, u64, u64),
    /// Whether a frame of the client waited at the port when the owner's turn began.
    waiting: bool,
    /// Whether the owner's receive returned its transport closed in that turn.
    closed: bool,
    /// Datagrams the transport reported received and GET frames that reached the serve core in that turn, and
    /// the requests the owner holds behind it.
    taken: (u64, u64, u32),
}

/// The history of a GET asked inside the hold, over a port whose recovery leaves the link as `port` scripts it:
/// the owner's turn runs at the time read before the hold while the client's GET frame waits at the port.
fn turn_whose_recovery_closed_the_port(port: impl FnOnce(&mut MockPort)) -> ClosedTurn {
    let storage = storage(8);
    let object = payload(40_000, 41);
    let mut c = composed(&storage, &[(key(1), 0, &object)], port);
    c.turns(20);
    let before = (c.owner.transport().report(), c.owner.report());
    let read_us = c.turn * 100;
    c.port().reset = true;
    c.owner_held(ASKED, false);
    c.client
        .get(key(1), 0, 1 << 20, c.turn * 100, WAIT_INSIDE_US)
        .expect("premise: the client's session admits the GET");
    c.owner_held(HELD - ASKED, false);
    for _ in 0..HEALTHY {
        if !c.port().arriving.is_empty() {
            break;
        }
        c.owner_held(1, true);
    }
    let waiting = !c.port().arriving.is_empty();
    c.owner_turn_at(read_us);
    let (transport, owner) = (c.owner.transport().report(), c.owner.report());
    let seen = ClosedTurn {
        recovered: (
            c.owner.transport().link(),
            transport.resets - before.0.resets,
            transport.recoveries - before.0.recoveries,
        ),
        waiting,
        closed: c.owner.transport_closed(),
        taken: (
            owner.received - before.1.received,
            owner.get_frames - before.1.get_frames,
            c.census().live(),
        ),
    };
    drop(c);
    drop(storage);
    seen
}

/// A recovery that leaves the link down or lost closes the transport, and the turn whose reclaim ran it goes
/// on: its receive returns closed ahead of the port's ring, so with the client's GET frame waiting at the
/// port the owner takes no datagram and admits no request at the time read before the hold.
#[test]
fn a_turn_whose_recovery_closed_the_port_takes_no_frame_at_the_time_before_the_hold() {
    let down = turn_whose_recovery_closed_the_port(|port| port.restart_error = Some(libc::EIO));
    let lost = turn_whose_recovery_closed_the_port(|port| port.proven_stops = 0);
    for (seen, link) in [(down, Link::Down), (lost, Link::Lost)] {
        assert_eq!(
            seen.recovered,
            (link, 1, 0),
            "premise: the owner's turn ran one recovery, which left the link {link:?}: {seen:?}"
        );
        assert!(
            seen.waiting,
            "premise: a GET frame of the client waited at the port when the turn began: {seen:?}"
        );
        assert!(
            seen.closed,
            "the turn's receive returned the transport closed: {seen:?}"
        );
        assert_eq!(
            seen.taken,
            (0, 0, 0),
            "the turn took no datagram and no GET frame, and the owner holds no request: {seen:?}"
        );
    }
}
