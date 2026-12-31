//! A get that reached no owner owes no CANCEL: the fetch core queues a CANCEL, and leaves the request's wire identity with its wire slot, only for a request of which a GET frame stands with the transport, handed to a send and not put back.
//!
//! The tests sit at the fetch core (`net::fetch_tests::Fetcher`, which pairs `FetchCore` with its request namespace). One function, `ended`, brings a GET to one of three standings of its first GET frame and ends it by one of three causes; each expected reading is written out by hand beside its row. The last case holds what the wire slot keeps of the request ahead of such a get.

use super::datagram::PeerId;
use super::fetch::{Asked, Outcome, Releases};
use super::fetch_tests::{Fetcher, client, datagram, hit_for, lease_of};
use super::frame::{Header, Kind, Status};
use super::session::{Admitted, Caps};
use crate::storage::{Crc32c, EngineBudget};

/// One wire slot, so two requests of a case follow each other on it.
const SESSION: Admitted = Admitted {
    peer: PeerId(0),
    epoch: 3,
    caps: Caps {
        slots: 1,
        window: 8,
    },
};

/// The wait of a request, which is its deadline: each starts at time zero.
const WAIT_US: u64 = 10_000;

/// How the request's first GET frame stands when the request ends.
#[derive(Debug, Clone, Copy)]
enum Get {
    /// No poll ran, so no send was handed it.
    Unpolled,
    /// A poll handed it to its send, the transport refused that send, and the client put it back.
    PutBack,
    /// A poll handed it to its send, and nothing put it back.
    Handed,
}

/// What ends the request.
#[derive(Debug, Clone, Copy)]
enum End {
    /// The tick at its deadline.
    Deadline,
    /// The application's cancel.
    Cancel,
    /// The cancel of every request, as the client's close makes it.
    CancelAll,
}

/// What a run read: the outcome, whether a frame was due at the end, whether the request retired ahead of any further poll, the kind and status of each frame the next poll sent, whether the request retired behind that poll, and the receive boxes left reserved.
type Read = (Option<Outcome>, bool, bool, Vec<(Kind, u16)>, bool, u32);

fn one_slot(releases: &Releases) -> Fetcher<'_> {
    client(releases, 1, 8, 64)
}

/// The header of the one frame a poll of `client` at time zero hands to its send, with what puts that frame back.
fn handed(client: &mut Fetcher<'_>) -> (Header, Asked) {
    let mut frame = None;
    client.poll(0, 4, |ask| {
        frame = Some((ask.header, Asked::from(&ask)));
        true
    });
    frame.expect("a frame was due")
}

fn ended(get: Get, end: End) -> Read {
    let releases = Releases::new(1, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut client = one_slot(&releases);
    let id = client
        .fetch(SESSION, [7; 32], 0, 1 << 20, 0, WAIT_US)
        .unwrap();
    match get {
        Get::Unpolled => {}
        Get::PutBack => {
            let (_, frame) = handed(&mut client);
            client.unsend(frame);
        }
        Get::Handed => _ = handed(&mut client),
    }
    match end {
        End::Deadline => client.tick(WAIT_US),
        End::Cancel => client.cancel(id),
        End::CancelAll => client.cancel_all(),
    }
    client.check_timers();
    let (outcome, due) = (client.outcome(id), client.due());
    let retired_at_once = client.close(id);
    let mut frames = Vec::new();
    client.poll(WAIT_US, 4, |ask| {
        frames.push((ask.header.kind, ask.header.status));
        true
    });
    let retired = retired_at_once || client.close(id);
    (
        outcome,
        due,
        retired_at_once,
        frames,
        retired,
        client.reserved(),
    )
}

/// A request of which no GET frame stands with the transport, whether no poll handed one over or the one handed over was put back, ends with nothing due, sends no frame and retires at once with its boxes returned, by its deadline, by a cancel and by the cancel of every request alike.
///
/// The case rejects a core that queues a CANCEL for such a request: that request reads a frame due, refuses to retire until a poll sent the CANCEL, and sends it.
#[test]
fn a_get_with_no_get_frame_out_ends_with_no_cancel_and_retires_at_once() {
    for get in [Get::Unpolled, Get::PutBack] {
        for (end, status) in [
            (End::Deadline, Status::TimedOut),
            (End::Cancel, Status::Cancelled),
            (End::CancelAll, Status::Cancelled),
        ] {
            assert_eq!(
                ended(get, end),
                (Some(Outcome::Failed(status)), false, true, vec![], true, 0),
                "{get:?} {end:?}"
            );
        }
    }
}

/// A request whose GET frame was handed to a send and not put back keeps its request until its CANCEL was handed over: a frame is due, the request does not retire ahead of the poll, the poll sends one CANCEL with the cause's status, and the request retires behind it.
///
/// The case rejects a core that lets such a request go with its CANCEL unsent, which would tell its owner nothing.
#[test]
fn a_get_whose_get_frame_is_out_ends_with_its_cancel_and_retires_behind_it() {
    for (end, status) in [
        (End::Deadline, Status::TimedOut),
        (End::Cancel, Status::Cancelled),
        (End::CancelAll, Status::Cancelled),
    ] {
        let cancel = vec![(Kind::Cancel, status as u16)];
        assert_eq!(
            ended(Get::Handed, end),
            (Some(Outcome::Failed(status)), true, false, cancel, true, 0),
            "{end:?}"
        );
    }
}

/// A wire slot keeps the identity of the request it last told its owner of, so a late frame of that request is answered with a CANCEL. A request behind it on the slot that reached no owner leaves that record as it stands: the first request's GET went out and it was cancelled and retired, the second ends at its deadline with no GET out and retires at once, and a DATA frame of the first that arrives then draws one CANCEL `Cancelled` under the first request's wire ID.
///
/// The case rejects a core that replaces the slot's record with the identity of a request that reached no owner: the late frame then names no record and draws nothing.
#[test]
fn a_get_that_reached_no_owner_leaves_its_wire_slot_s_record_of_the_request_ahead_of_it() {
    let crc = Crc32c::detect();
    let pool = super::packet::test_pool(4, 2).unwrap();
    let releases = Releases::new(1, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut client = one_slot(&releases);
    let first = client
        .fetch(SESSION, [7; 32], 0, 1 << 20, 0, WAIT_US)
        .unwrap();
    let (get, _) = handed(&mut client);
    client.cancel(first);
    let (cancel, _) = handed(&mut client);
    assert_eq!(
        (cancel.kind, cancel.request, cancel.status),
        (Kind::Cancel, get.request, Status::Cancelled as u16)
    );
    assert!(client.close(first));
    let second = client
        .fetch(SESSION, [8; 32], 0, 1 << 20, 0, WAIT_US)
        .unwrap();
    client.tick(WAIT_US);
    assert_eq!(
        client.outcome(second),
        Some(Outcome::Failed(Status::TimedOut))
    );
    assert!(client.close(second), "the second request reached no owner");
    let late = hit_for(&get, 8192);
    let bytes = datagram(crc, late, SESSION.epoch, 1, [&[0; 8192], &[]]);
    client.data(SESSION, &late, lease_of(&pool, &bytes), WAIT_US);
    let mut frames = Vec::new();
    client.poll(WAIT_US, 4, |ask| {
        let header = ask.header;
        frames.push((header.kind, header.request, header.status));
        true
    });
    assert_eq!(
        frames,
        [(Kind::Cancel, get.request, Status::Cancelled as u16)],
        "the late frame of the first request draws its CANCEL"
    );
}
