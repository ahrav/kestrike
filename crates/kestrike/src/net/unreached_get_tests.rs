//! A get that reached no owner owes no CANCEL: the fetch core queues a CANCEL, and leaves the request's wire identity with its wire slot, only for a request of which a GET frame stands with the transport, handed to a send and not put back.
//!
//! The tests sit at the fetch core (`net::fetch_tests::Fetcher`, which pairs `FetchCore` with its request namespace) and drive it as the client does: each poll is the staging hand-out, `FetchCore::stage`, behind which a case reports the transport's verdict on a frame by `taken` or `unsend`, or leaves it unreported as a call that failed. One function, `ended`, brings a GET to one of three standings of its first GET frame and ends it by one of three causes; each expected reading is written out by hand beside its row. The last case holds what the wire slot keeps of the request ahead of such a get.

use super::datagram::PeerId;
use super::fetch::{Asked, GAP_WAIT_US, Outcome, Releases};
use super::fetch_tests::{Fetcher, client, hit_for, lease_of, owner_frame};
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
    /// A poll handed it to its send, and the transport took the datagram.
    Taken,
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
    client.stage(0, 4, |ask| {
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
        Get::Taken => {
            let (_, frame) = handed(&mut client);
            client.taken(&[frame], 0);
        }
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
    client.stage(WAIT_US, 4, |ask| {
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

/// A request whose GET frame was handed to a send and not put back, whether or not the transport reported the datagram taken, keeps its request until its CANCEL was handed over: a frame is due, the request does not retire ahead of the poll, the poll sends one CANCEL with the cause's status, and the request retires behind it.
///
/// The case rejects a core that lets such a request go with its CANCEL unsent, which would tell its owner nothing.
#[test]
fn a_get_whose_get_frame_is_out_ends_with_its_cancel_and_retires_behind_it() {
    for get in [Get::Handed, Get::Taken] {
        for (end, status) in [
            (End::Deadline, Status::TimedOut),
            (End::Cancel, Status::Cancelled),
            (End::CancelAll, Status::Cancelled),
        ] {
            let cancel = vec![(Kind::Cancel, status as u16)];
            assert_eq!(
                ended(get, end),
                (Some(Outcome::Failed(status)), true, false, cancel, true, 0),
                "{get:?} {end:?}"
            );
        }
    }
}

/// A wire slot keeps the identity of the request it last told its owner of, so a late frame of that request is answered with a CANCEL. A request behind it on the slot that reached no owner leaves that record as it stands: the transport took the first request's GET, and the request was cancelled and retired; the second ends at its deadline with no GET out and retires at once, and a DATA frame of the first that arrives then draws one CANCEL `Cancelled` under the first request's wire ID. A poll between the second request's close and that frame sends nothing, and so does the poll behind the CANCEL, so the CANCEL is the late frame's answer alone.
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
    let (get, frame) = handed(&mut client);
    // The transport took the first request's GET, so the DATA frame below is one its owner can have sent.
    client.taken(&[frame], 0);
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
    assert_eq!(
        sent(&mut client, WAIT_US),
        [],
        "the second request's end and its close made no frame due"
    );
    let (late, bytes) = owner_frame(crc, hit_for(&get, 8192), SESSION.epoch, 1, &[0; 8192]);
    client.data(SESSION, &late, lease_of(&pool, &bytes), WAIT_US);
    let mut frames = Vec::new();
    client.stage(WAIT_US, 4, |ask| {
        let header = ask.header;
        frames.push((header.kind, header.request, header.status));
        true
    });
    assert_eq!(
        frames,
        [(Kind::Cancel, get.request, Status::Cancelled as u16)],
        "the late frame of the first request draws its CANCEL"
    );
    assert_eq!(
        sent(&mut client, WAIT_US),
        [],
        "and that CANCEL leaves once"
    );
}

/// The kind and wire ID of each frame one poll of `client` at `now_us` hands over, behind a tick at that time.
fn sent(client: &mut Fetcher<'_>, now_us: u64) -> Vec<(Kind, u64)> {
    client.tick(now_us);
    let mut frames = Vec::new();
    client.stage(now_us, 4, |ask| {
        frames.push((ask.header.kind, ask.header.request));
        true
    });
    frames
}

/// What a run behind a finished hit read: the hit's wire ID, the later request's, whether the later request retired ahead of any further poll, the frames the next poll sent, and the frames a second copy of the hit's DATA frame then drew.
type Behind = (u64, u64, bool, Vec<(Kind, u64)>, Vec<(Kind, u64)>);

/// Finishes a hit on the one wire slot and retires it while its final ACK waits, places a later request on the slot, brings that request's first GET to the standing `get` at time zero, ahead of the final ACK's time, and ends the request by `end`.
fn behind_a_hit(get: Get, end: End) -> Behind {
    let crc = Crc32c::detect();
    let pool = super::packet::test_pool(4, 2).unwrap();
    let releases = Releases::new(1, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut client = one_slot(&releases);
    let hit = client
        .fetch(SESSION, [7; 32], 1 << 10, 1 << 20, 0, WAIT_US)
        .unwrap();
    let (hit_get, frame) = handed(&mut client);
    client.taken(&[frame], 0);
    let fragment = hit_for(&hit_get, 1000);
    let (data, bytes) = owner_frame(crc, fragment, SESSION.epoch, 1, &[7; 1000]);
    client.data(SESSION, &data, lease_of(&pool, &bytes), 0);
    assert_eq!(client.outcome(hit), Some(Outcome::Complete));
    drop(client.take(hit).expect("the fragment"));
    assert!(
        client.close(hit),
        "premise: the hit retires while its final ACK waits"
    );
    let later = client
        .fetch(SESSION, [8; 32], 1 << 10, 1 << 20, 0, WAIT_US)
        .unwrap();
    let later_wire = match get {
        Get::Unpolled => None,
        Get::PutBack | Get::Handed | Get::Taken => {
            let (later_get, frame) = handed(&mut client);
            assert_eq!(
                later_get.kind,
                Kind::Get,
                "premise: the final ACK is not yet due"
            );
            match get {
                Get::PutBack => client.unsend(frame),
                Get::Taken => client.taken(&[frame], 0),
                Get::Unpolled | Get::Handed => {}
            }
            Some(later_get.request)
        }
    };
    match end {
        End::Deadline => client.tick(WAIT_US),
        End::Cancel => client.cancel(later),
        End::CancelAll => client.cancel_all(),
    }
    client.check_timers();
    let retired_at_once = client.close(later);
    let frames = sent(&mut client, WAIT_US);
    let later_wire = later_wire.or_else(|| {
        frames
            .iter()
            .find(|frame| frame.0 == Kind::Cancel)
            .map(|frame| frame.1)
    });
    if !retired_at_once {
        assert!(client.close(later), "the request retires behind its CANCEL");
    }
    // The owner's resend of the hit's fragment is a frame of its own, under its next send sequence, as the session admits one.
    let (resent, bytes) = owner_frame(crc, fragment, SESSION.epoch, 2, &[7; 1000]);
    client.data(SESSION, &resent, lease_of(&pool, &bytes), WAIT_US);
    let replay = sent(&mut client, WAIT_US);
    (
        hit_get.request,
        later_wire.unwrap_or(0),
        retired_at_once,
        frames,
        replay,
    )
}

/// A get that reached no owner leaves its wire slot as it found it. The slot keeps a finished hit's receipt, by which it sends the hit's final ACK at its time and again for a further frame of the hit; a later request on the slot takes that receipt away only where the transport took its first GET or a CANCEL is owed for it. With no poll, or with its GET handed over and put back, the later request ends with no CANCEL and retires at once, the hit's final ACK leaves at its time, and a second copy of the hit's DATA frame draws that ACK again. With its GET handed over and not put back, taken or not, the later request sends its CANCEL, the hit's final ACK never leaves, and a frame of the hit draws nothing.
///
/// The case rejects a core that drops the kept receipt where it hands the later GET to a send: a GET the transport then refused would leave the owner neither the hit's final ACK nor a CANCEL. It also rejects a core that keeps the receipt beside a CANCEL it owes, which would send both.
#[test]
fn a_get_behind_a_finished_hit_takes_its_receipt_only_with_a_get_taken_or_a_cancel_owed() {
    for end in [End::Deadline, End::Cancel, End::CancelAll] {
        for get in [Get::Unpolled, Get::PutBack] {
            let (hit, _, retired_at_once, frames, replay) = behind_a_hit(get, end);
            assert_eq!(
                (retired_at_once, frames, replay),
                (true, vec![(Kind::Ack, hit)], vec![(Kind::Ack, hit)]),
                "{get:?} {end:?}"
            );
        }
        for get in [Get::Handed, Get::Taken] {
            let (hit, later, retired_at_once, frames, replay) = behind_a_hit(get, end);
            assert_ne!(hit, later, "premise: two requests of one wire slot");
            assert_eq!(
                hit >> 48,
                later >> 48,
                "premise: two requests of one wire slot"
            );
            assert_eq!(
                (retired_at_once, frames, replay),
                (false, vec![(Kind::Cancel, later)], vec![]),
                "{get:?} {end:?}"
            );
        }
    }
}

/// The transport's verdict on the two frames of one poll: a finished hit's final ACK, which the poll hands over first, and the first GET of the request behind the hit on its wire slot. A transport takes a prefix of the datagrams it is offered or fails the call, which loses the call's leading datagram alone, so it cannot refuse the ACK and take the GET behind it.
#[derive(Debug, Clone, Copy)]
enum Verdict {
    /// It refused the call, and the client put both frames back.
    BothRefused,
    /// It failed the call that led with the ACK's datagram, which counts the ACK as sent and lost with nothing put back, and took the GET's datagram in the call behind it.
    AckFailed,
    /// It took the ACK's datagram and refused the GET's.
    AckTaken,
}

/// What a run of one poll with both frames read: the hit's wire ID, the later request's, the frames that a second copy of the hit's DATA frame drew behind the verdict where the later GET was taken, whether the later request retired at once behind its cancel, the frames the next poll sent, and the frames a second copy of the hit's DATA frame then drew.
type Together = (
    u64,
    u64,
    Option<Vec<(Kind, u64)>>,
    bool,
    Vec<(Kind, u64)>,
    Vec<(Kind, u64)>,
);

/// Finishes a hit on the one wire slot and retires it, places a later request on the slot, lets the final ACK's time come, hands both frames over in one poll, reports `verdict`, and cancels the later request.
fn in_one_poll(verdict: Verdict) -> Together {
    let crc = Crc32c::detect();
    let pool = super::packet::test_pool(4, 2).unwrap();
    let releases = Releases::new(1, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut client = one_slot(&releases);
    let hit = client
        .fetch(SESSION, [7; 32], 1 << 10, 1 << 20, 0, WAIT_US)
        .unwrap();
    let (hit_get, frame) = handed(&mut client);
    client.taken(&[frame], 0);
    let fragment = hit_for(&hit_get, 1000);
    let (data, bytes) = owner_frame(crc, fragment, SESSION.epoch, 1, &[7; 1000]);
    client.data(SESSION, &data, lease_of(&pool, &bytes), 0);
    assert_eq!(client.outcome(hit), Some(Outcome::Complete));
    drop(client.take(hit).expect("the fragment"));
    assert!(
        client.close(hit),
        "premise: the hit retires while its final ACK waits"
    );
    let later = client
        .fetch(SESSION, [8; 32], 1 << 10, 1 << 20, 0, WAIT_US)
        .unwrap();
    client.tick(GAP_WAIT_US);
    let mut handed = Vec::new();
    client.stage(GAP_WAIT_US, 4, |ask| {
        handed.push((ask.header.kind, ask.header.request, Asked::from(&ask)));
        true
    });
    // One poll hands the slot's kept final ACK over ahead of the scan's GET, and a transport takes a prefix of what it is offered, so each verdict below is one on this ordered pair.
    let later_wire = client.wire(later).expect("a live request");
    let offered: Vec<(Kind, u64)> = handed.iter().map(|frame| (frame.0, frame.1)).collect();
    assert_eq!(
        offered,
        [(Kind::Ack, hit_get.request), (Kind::Get, later_wire)],
        "premise: the poll hands the hit's final ACK over first and the later GET behind it"
    );
    let (ack, get) = (handed[0].2, handed[1].2);
    let quiet = match verdict {
        Verdict::BothRefused => {
            client.unsend(ack);
            client.unsend(get);
            None
        }
        Verdict::AckFailed => {
            client.taken(&[get], GAP_WAIT_US);
            let (resent, bytes) = owner_frame(crc, fragment, SESSION.epoch, 2, &[7; 1000]);
            client.data(SESSION, &resent, lease_of(&pool, &bytes), GAP_WAIT_US);
            Some(sent(&mut client, GAP_WAIT_US))
        }
        Verdict::AckTaken => {
            client.unsend(get);
            None
        }
    };
    client.cancel(later);
    client.check_timers();
    let retired_at_once = client.close(later);
    let frames = sent(&mut client, GAP_WAIT_US);
    if !retired_at_once {
        assert!(client.close(later), "the request retires behind its CANCEL");
    }
    // Each resend of the hit's fragment is a frame of its own, under a later send sequence of the owner's, as the session admits one.
    let (resent, bytes) = owner_frame(crc, fragment, SESSION.epoch, 3, &[7; 1000]);
    client.data(SESSION, &resent, lease_of(&pool, &bytes), GAP_WAIT_US);
    let replay = sent(&mut client, GAP_WAIT_US);
    (
        hit_get.request,
        later_wire,
        quiet,
        retired_at_once,
        frames,
        replay,
    )
}

/// One poll can hand over a finished hit's final ACK and the first GET of the request behind the hit on its wire slot, and each frame follows the transport's verdict on its own datagram. Both refused: the later request ends with no CANCEL, and the final ACK is due again and leaves. The ACK's call failed and the GET taken in the call behind it: a failed call counts its leading datagram as sent and lost, so the ACK is not put back; the receipt went with the taken GET, so a second copy of the hit's DATA frame behind it draws nothing, nothing leaves until the later request's CANCEL, and a frame of the hit draws nothing behind that either. The ACK taken and the GET refused: the later request ends with no CANCEL, the ACK that left is not sent a second time, and a second copy of the hit's DATA frame still draws it.
///
/// The case rejects a core that drops the receipt at the hand-over, which loses a refused final ACK beside a refused GET, and a core that keeps the receipt behind a taken GET, which answers a late frame of the hit with a final ACK the owner no longer reads.
#[test]
fn a_final_ack_and_the_get_behind_it_in_one_poll_each_follow_the_verdict_on_their_datagram() {
    let (hit, _, quiet, retired_at_once, frames, replay) = in_one_poll(Verdict::BothRefused);
    assert_eq!(
        (quiet, retired_at_once, frames, replay),
        (None, true, vec![(Kind::Ack, hit)], vec![(Kind::Ack, hit)])
    );
    let (_, later, quiet, retired_at_once, frames, replay) = in_one_poll(Verdict::AckFailed);
    assert_eq!(
        (quiet, retired_at_once, frames, replay),
        (Some(vec![]), false, vec![(Kind::Cancel, later)], vec![])
    );
    let (hit, _, quiet, retired_at_once, frames, replay) = in_one_poll(Verdict::AckTaken);
    assert_eq!(
        (quiet, retired_at_once, frames, replay),
        (None, true, vec![], vec![(Kind::Ack, hit)])
    );
}
