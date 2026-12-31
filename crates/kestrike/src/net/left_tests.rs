//! When the reader receives a DATA frame for an application-cancelled GET, it marks one CANCEL due for that wire ID, even after the GET record retires. Matching frames received before the next poll share that CANCEL.

use crate::storage::{CacheVersion, Crc32c, EngineBudget};

use super::client_namespace::{ClientRequests, Left};
use super::datagram::HEADER_LEN;
use super::fetch::{Asked, Outcome, Releases};
use super::fetch_tests::{Fetcher, SESSION, client, hit_for, last_sent, lease_of};
use super::frame::{Header, Kind, Status, encode};
use super::namespace::Operation;
use super::owner_tests::key;
use super::packet::test_pool;
use super::requests::{RequestId, RequestTable};
use super::serve::header;
use super::session::Admitted;
use super::upload::{UploadConfig, UploadCore, UploadOutcome};
use super::upload_outcome_tests::{DEADLINE_US, FOREIGN, reply, sent};

const FRAGMENT: u64 = 8192;

fn polled(client: &mut Fetcher<'_>, budget: usize) -> Vec<(Kind, u64, u16)> {
    let mut frames = Vec::new();
    client.poll(0, budget, |ask| {
        let Header {
            kind,
            request,
            status,
            ..
        } = ask.header;
        frames.push((kind, request, status));
        true
    });
    client.check_timers();
    frames
}

fn fetched(client: &mut Fetcher<'_>, key: [u8; 32]) -> (RequestId, Header) {
    let id = client
        .fetch(SESSION, key, 0, 1 << 20, 0, 1_000_000)
        .unwrap();
    (id, last_sent(client, 0))
}

fn cancelled(client: &mut Fetcher<'_>, key: [u8; 32]) -> (RequestId, Header) {
    let (id, get) = fetched(client, key);
    client.cancel(id);
    let cancel = (Kind::Cancel, get.request, Status::Cancelled as u16);
    assert_eq!(polled(client, 4), [cancel], "the cancel sends one CANCEL");
    (id, get)
}

fn data_for(get: &Header, index: u32, total: u64) -> (Header, Vec<u8>) {
    let body = vec![index as u8; FRAGMENT as usize];
    let data = Header {
        kind: Kind::Data,
        index,
        offset: u64::from(index) * FRAGMENT,
        principal: 1,
        key_epoch: 1,
        owner_nonce: [0x0A; 16],
        client_nonce: [0x0C; 16],
        epoch: SESSION.epoch,
        sequence: 1,
        datagram_len: FRAGMENT as u32,
        ..hit_for(get, total)
    };
    let mut out = [0u8; HEADER_LEN];
    encode(Crc32c::detect(), &data, [&body, &[]], &mut out).expect("a canonical frame");
    let mut bytes = out.to_vec();
    bytes.extend_from_slice(&body);
    (data, bytes)
}

#[test]
fn the_data_frames_of_a_cancelled_get_draw_at_most_one_cancel_a_poll() {
    let pool = test_pool(4, 2).unwrap();
    let releases = Releases::new(2, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut client = client(&releases, 2, 4, 8);
    let (id, get) = cancelled(&mut client, [7; 32]);
    let again = [(Kind::Cancel, get.request, Status::Cancelled as u16)];
    let (data, bytes) = data_for(&get, 0, 2 * FRAGMENT);
    client.data(SESSION, &data, lease_of(&pool, &bytes), 0);
    assert!(client.due(), "the CANCEL waits for the next poll");
    assert_eq!(
        polled(&mut client, 4),
        again,
        "a fragment of the live record"
    );
    assert_eq!(polled(&mut client, 4), [], "one frame draws one CANCEL");
    assert!(client.close(id), "the cancelled GET retires");
    let (second, second_bytes) = data_for(&get, 1, 2 * FRAGMENT);
    client.data(SESSION, &data, lease_of(&pool, &bytes), 0);
    client.data(SESSION, &second, lease_of(&pool, &second_bytes), 0);
    assert_eq!(
        polled(&mut client, 4),
        again,
        "two frames of the retired GET"
    );
    assert!(!client.due());
    assert_eq!(pool.report().free, 4, "each DATA frame's box returned");
    let (expired, get) = fetched(&mut client, [8; 32]);
    client.tick(1_000_000);
    let timed_out = [(Kind::Cancel, get.request, Status::TimedOut as u16)];
    assert_eq!(
        polled(&mut client, 4),
        timed_out,
        "the wait's end sends CANCEL TimedOut"
    );
    assert!(client.close(expired), "the expired GET retires");
    let (data, bytes) = data_for(&get, 0, FRAGMENT);
    client.data(SESSION, &data, lease_of(&pool, &bytes), 1_000_000);
    assert_eq!(
        polled(&mut client, 4),
        timed_out,
        "the CANCEL keeps the status of the first"
    );
    let (unsent, get) = fetched(&mut client, [9; 32]);
    client.cancel(unsent);
    let (data, bytes) = data_for(&get, 0, FRAGMENT);
    client.data(SESSION, &data, lease_of(&pool, &bytes), 1_000_000);
    let once = [(Kind::Cancel, get.request, Status::Cancelled as u16)];
    assert_eq!(
        polled(&mut client, 4),
        once,
        "a fragment ahead of the first CANCEL draws no second one"
    );
}

#[test]
fn a_frame_of_a_get_the_owner_ended_or_of_a_live_get_draws_no_cancel() {
    let pool = test_pool(4, 2).unwrap();
    let releases = Releases::new(2, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut client = client(&releases, 2, 4, 8);
    let (complete, get) = fetched(&mut client, [7; 32]);
    let (data, bytes) = data_for(&get, 0, FRAGMENT);
    client.data(SESSION, &data, lease_of(&pool, &bytes), 0);
    assert_eq!(client.outcome(complete), Some(Outcome::Complete));
    let receipt = (Kind::Ack, get.request, 0);
    assert_eq!(
        polled(&mut client, 4),
        [],
        "the final ACK waits one gap wait in the kept record"
    );
    for retired in [false, true] {
        assert!(
            !retired || client.close(complete),
            "the complete GET retires"
        );
        client.data(SESSION, &data, lease_of(&pool, &bytes), 0);
        assert_eq!(
            polled(&mut client, 4),
            [receipt],
            "a late copy of a complete GET draws its final ACK, retired {retired}"
        );
    }
    let (missing, get) = fetched(&mut client, [8; 32]);
    let miss = Header {
        kind: Kind::Error,
        status: Status::Missing as u16,
        ..get
    };
    client.error(SESSION, &miss);
    assert_eq!(client.outcome(missing), Some(Outcome::Missing));
    let (data, bytes) = data_for(&get, 0, FRAGMENT);
    for retired in [false, true] {
        assert!(!retired || client.close(missing), "the missing GET retires");
        client.data(SESSION, &data, lease_of(&pool, &bytes), 0);
        assert_eq!(
            polled(&mut client, 4),
            [],
            "a fragment behind the owner's ERROR"
        );
    }
    let (_, get) = fetched(&mut client, [9; 32]);
    let (data, bytes) = data_for(&get, 0, 2 * FRAGMENT);
    client.data(SESSION, &data, lease_of(&pool, &bytes), 0);
    assert_eq!(
        polled(&mut client, 4),
        [],
        "the receipt of fragment 0 waits"
    );
    client.data(SESSION, &data, lease_of(&pool, &bytes), 0);
    assert_eq!(
        polled(&mut client, 4),
        [(Kind::Ack, get.request, 0)],
        "a live GET answers a second copy of fragment 0 with its ACK"
    );
}

#[test]
fn a_late_fragment_of_a_cancelled_get_names_that_get_and_the_next_get_of_its_wire_slot_completes() {
    let pool = test_pool(4, 2).unwrap();
    let releases = Releases::new(2, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut client = client(&releases, 2, 4, 8);
    let (old, ended) = cancelled(&mut client, [7; 32]);
    assert!(client.close(old), "the cancelled GET retires");
    let (next, get) = fetched(&mut client, [7; 32]);
    assert_eq!(
        (
            RequestId::from_wire(get.request).slot(),
            get.request > ended.request
        ),
        (RequestId::from_wire(ended.request).slot(), true),
        "the next GET takes the cancelled GET's wire slot under a later generation"
    );
    let (late, late_bytes) = data_for(&ended, 0, FRAGMENT);
    client.data(SESSION, &late, lease_of(&pool, &late_bytes), 0);
    let cancel = (Kind::Cancel, ended.request, Status::Cancelled as u16);
    assert_eq!(
        polled(&mut client, 4),
        [cancel],
        "the CANCEL names the cancelled GET"
    );
    assert_eq!(client.outcome(next), None, "the live GET stays undecided");
    let (data, bytes) = data_for(&get, 0, FRAGMENT);
    client.data(SESSION, &data, lease_of(&pool, &bytes), 0);
    assert_eq!(client.outcome(next), Some(Outcome::Complete));
    let lease = client.take(next).expect("the fragment");
    assert!(
        lease.bytes() == &bytes[HEADER_LEN..],
        "the live GET is handed its own fragment"
    );
}

#[test]
fn a_cancel_the_transport_did_not_take_stays_due_and_a_due_cancel_leaves_ahead_of_the_poll_s_gets()
{
    let pool = test_pool(4, 2).unwrap();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut client = client(&releases, 4, 4, 16);
    let (old, ended) = cancelled(&mut client, [7; 32]);
    assert!(client.close(old), "the cancelled GET retires");
    let (data, bytes) = data_for(&ended, 0, FRAGMENT);
    let cancel = (Kind::Cancel, ended.request, Status::Cancelled as u16);
    client.data(SESSION, &data, lease_of(&pool, &bytes), 0);
    client.poll(0, 4, |_| false);
    assert!(client.due(), "a refused CANCEL stays due");
    let mut staged = None;
    client.poll(0, 4, |ask| {
        staged = Some(Asked::from(&ask));
        true
    });
    assert!(!client.due(), "a staged CANCEL is sent");
    client.unsend(staged.expect("the staged CANCEL"));
    assert!(client.due(), "a CANCEL the transport left is due again");
    let gets = [8, 9, 10, 11].map(|n| {
        client
            .fetch(SESSION, [n; 32], 0, 1 << 20, 0, 1_000_000)
            .unwrap()
    });
    let wires = gets.map(|id| client.wire(id).expect("a live GET"));
    assert_eq!(
        polled(&mut client, 3),
        [cancel, (Kind::Get, wires[1], 0), (Kind::Get, wires[2], 0)],
        "the due CANCEL leaves ahead of the poll's first GET"
    );
    client.data(SESSION, &data, lease_of(&pool, &bytes), 0);
    assert_eq!(
        polled(&mut client, 8),
        [cancel, (Kind::Get, wires[3], 0), (Kind::Get, wires[0], 0)],
        "a CANCEL due behind the scan's cursor leaves ahead of the GETs as well"
    );
    assert!(!client.due());
    client.data(SESSION, &data, lease_of(&pool, &bytes), 0);
    client.end_session(SESSION.epoch, Status::SessionMismatch);
    assert_eq!(
        polled(&mut client, 4),
        [],
        "the session's end removes the identity"
    );
    client.data(SESSION, &data, lease_of(&pool, &bytes), 0);
    assert_eq!(
        polled(&mut client, 4),
        [],
        "a fragment behind the session's end"
    );
}

const RETRY_US: u64 = 1_000;
const SERIAL: u64 = 5;

fn uploads(releases: &Releases) -> (ClientRequests<'_>, UploadCore<'_>) {
    let mut budget = EngineBudget::new(1 << 20);
    let mut requests =
        ClientRequests::new(RequestTable::new(4, 1, 4), releases, &mut budget).unwrap();
    let config = UploadConfig {
        retry_us: RETRY_US,
        attempts: 3,
    };
    let core = UploadCore::new(config, Box::default(), &mut requests, &mut budget).unwrap();
    (requests, core)
}

fn begun(core: &mut UploadCore<'_>, requests: &mut ClientRequests<'_>, n: u8) -> (RequestId, Left) {
    let id = core
        .put(requests, SESSION, key(n), CacheVersion(0), 0, DEADLINE_US)
        .unwrap();
    assert_eq!(sent(core, requests, 0), [Kind::PutBegin]);
    let authority = reply(id, requests, Kind::PutAuthority, Status::Missing);
    assert!(
        core.receive(requests, SESSION, &authority, 0),
        "the AUTHORITY names the serial"
    );
    let left = Left {
        peer: SESSION.peer,
        epoch: SESSION.epoch,
        wire: requests.upload(id).unwrap().wire(),
        key: key(n),
        serial: SERIAL,
        status: Status::Cancelled,
        operation: Operation::Put,
    };
    (id, left)
}

fn silent(core: &mut UploadCore<'_>, requests: &mut ClientRequests<'_>, id: RequestId) -> u64 {
    let mut now_us = 0;
    while core.outcome(requests, id).is_none() {
        now_us += RETRY_US;
        assert!(
            now_us < DEADLINE_US / 2,
            "the resends run out ahead of the deadline"
        );
        core.tick(requests, now_us, &0);
        sent(core, requests, now_us);
    }
    assert_eq!(core.outcome(requests, id), Some(UploadOutcome::Unknown));
    now_us
}

fn refused_put(core: &mut UploadCore<'_>, requests: &mut ClientRequests<'_>, n: u8) {
    let id = core
        .put(requests, SESSION, key(n), CacheVersion(0), 0, DEADLINE_US)
        .unwrap();
    assert_eq!(sent(core, requests, 0), [Kind::PutBegin]);
    let refusal = reply(id, requests, Kind::PutError, Status::RequestPressure);
    assert!(
        core.receive(requests, SESSION, &refusal, 0),
        "the owner refuses the PUT"
    );
    assert!(core.close(requests, id), "the refused PUT retires");
}

fn answer_to(left: &Left, session: Admitted) -> (Admitted, Header) {
    let answer = Header {
        allocation: left.serial,
        status: Status::Cancelled as u16,
        ..header(Kind::PutError, left.wire, left.key)
    };
    (session, answer)
}

#[test]
fn an_upload_its_spent_resends_ended_sends_a_put_cancel_for_an_accepted_datagram_and_for_each_refused_put()
 {
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (mut requests, mut core) = uploads(&releases);
    let (id, left) = begun(&mut core, &mut requests, 6);
    core.prepare(&mut requests, id, 0, 0, 60_000).unwrap();
    let ended_us = silent(&mut core, &mut requests, id);
    core.tick(&mut requests, ended_us + 1, &0);
    assert_eq!(
        requests.take_left(),
        None,
        "the client accepted no datagram since the end"
    );
    core.tick(&mut requests, ended_us + 2, &1);
    assert_eq!(
        requests.take_left(),
        Some(left),
        "the first accepted datagram"
    );
    core.tick(&mut requests, ended_us + 3, &1);
    assert_eq!(requests.take_left(), None, "a second accepted datagram");
    assert!(
        core.abandon(&mut requests, id) && core.close(&mut requests, id),
        "the upload retires"
    );
    refused_put(&mut core, &mut requests, 7);
    assert_eq!(requests.take_left(), Some(left), "a refused PUT");
    let (next_session, answer) = answer_to(&left, FOREIGN);
    assert!(!core.receive(&mut requests, next_session, &answer, 0));
    refused_put(&mut core, &mut requests, 8);
    assert_eq!(
        requests.take_left(),
        Some(left),
        "an answer of another session settles nothing"
    );
    let (session, answer) = answer_to(&left, SESSION);
    assert!(
        !core.receive(&mut requests, session, &answer, 0),
        "the retired upload takes no frame"
    );
    refused_put(&mut core, &mut requests, 9);
    assert_eq!(
        requests.take_left(),
        None,
        "the owner's answer settled the identity"
    );
}

#[test]
fn an_upload_its_deadline_ended_leaves_no_identity() {
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (mut requests, mut core) = uploads(&releases);
    let (id, _) = begun(&mut core, &mut requests, 6);
    core.prepare(&mut requests, id, 0, 0, 60_000).unwrap();
    assert_eq!(sent(&mut core, &mut requests, 0), [Kind::PutPrepare]);
    core.tick(&mut requests, DEADLINE_US, &1);
    assert_eq!(core.outcome(&requests, id), Some(UploadOutcome::Unknown));
    core.tick(&mut requests, DEADLINE_US + 1, &1);
    refused_put(&mut core, &mut requests, 7);
    assert_eq!(requests.take_left(), None);
}

#[test]
fn the_owner_s_answer_to_the_client_s_put_cancel_settles_a_retained_upload_and_its_identity() {
    let failed = UploadOutcome::Failed(Status::Cancelled);
    for (kind, settled) in [
        (Kind::PutError, failed),
        (Kind::PutResult, UploadOutcome::Published),
    ] {
        let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
        let (mut requests, mut core) = uploads(&releases);
        let (id, left) = begun(&mut core, &mut requests, 6);
        core.prepare(&mut requests, id, 0, 0, 60_000).unwrap();
        let ended_us = silent(&mut core, &mut requests, id);
        core.tick(&mut requests, ended_us + 1, &1);
        assert_eq!(requests.take_left(), Some(left));
        let answer = reply(id, &requests, kind, Status::Cancelled);
        assert!(
            core.receive(&mut requests, SESSION, &answer, ended_us + 2),
            "the upload takes the {kind:?}"
        );
        assert_eq!(core.outcome(&requests, id), Some(settled));
        refused_put(&mut core, &mut requests, 7);
        assert_eq!(
            requests.take_left(),
            None,
            "the owner's {kind:?} settled the identity"
        );
    }
}

#[test]
fn the_owner_s_frame_of_an_upload_its_spent_resends_ended_draws_one_put_cancel() {
    for retired in [false, true] {
        let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
        let (mut requests, mut core) = uploads(&releases);
        let (id, left) = begun(&mut core, &mut requests, 6);
        core.prepare(&mut requests, id, 0, 0, 60_000).unwrap();
        let ended_us = silent(&mut core, &mut requests, id);
        assert!(
            !retired || core.abandon(&mut requests, id) && core.close(&mut requests, id),
            "the upload retires"
        );
        for kind in [Kind::PutReady, Kind::PutAck, Kind::PutAuthority] {
            let frame = Header {
                allocation: left.serial,
                ..header(kind, left.wire, left.key)
            };
            assert!(!core.receive(&mut requests, FOREIGN, &frame, ended_us));
            assert_eq!(
                requests.take_left(),
                None,
                "{kind:?} of another session, retired: {retired}"
            );
            assert!(
                !core.receive(&mut requests, SESSION, &frame, ended_us),
                "the ended upload takes no frame"
            );
            assert_eq!(
                requests.take_left(),
                Some(left),
                "{kind:?} of the ended upload, retired: {retired}"
            );
            assert_eq!(requests.take_left(), None, "one frame, one PUT CANCEL");
        }
        core.tick(&mut requests, ended_us + 1, &1);
        assert_eq!(
            requests.take_left(),
            None,
            "the upload's own frame stood for the first accepted datagram, retired: {retired}"
        );
        refused_put(&mut core, &mut requests, 7);
        assert_eq!(requests.take_left(), Some(left), "a refused PUT");
    }
}

#[test]
fn three_due_cancels_leave_one_a_poll_under_a_budget_of_one_over_a_board_of_64_slots() {
    let pool = test_pool(4, 2).unwrap();
    let releases = Releases::new(64, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut client = client(&releases, 64, 4, 16);
    let gets = [7, 8, 9].map(|n| fetched(&mut client, [n; 32]));
    for (id, _) in &gets {
        client.cancel(*id);
    }
    let cancels = gets.map(|(_, get)| (Kind::Cancel, get.request, Status::Cancelled as u16));
    assert_eq!(polled(&mut client, 8), cancels, "each cancel, one CANCEL");
    for (id, get) in &gets {
        assert!(client.close(*id), "the cancelled GET retires");
        let (data, bytes) = data_for(get, 0, FRAGMENT);
        client.data(SESSION, &data, lease_of(&pool, &bytes), 0);
    }
    for cancel in cancels {
        assert!(client.due(), "a CANCEL the budget left is due");
        assert_eq!(
            polled(&mut client, 1),
            [cancel],
            "a budget of one sends one CANCEL"
        );
    }
    assert!(!client.due());
    assert_eq!(polled(&mut client, 8), [], "each wire ID left once");
}

#[test]
fn an_accepted_datagram_and_a_refused_put_each_draw_one_put_cancel_for_each_ended_upload() {
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (mut requests, mut core) = uploads(&releases);
    let ended = [6, 7].map(|n| begun(&mut core, &mut requests, n));
    for (id, _) in &ended {
        core.prepare(&mut requests, *id, 0, 0, 60_000).unwrap();
    }
    let ended_us = silent(&mut core, &mut requests, ended[0].0);
    let unknown = Some(UploadOutcome::Unknown);
    assert_eq!(core.outcome(&requests, ended[1].0), unknown);
    let both = ended.map(|(_, left)| Some(left));
    let taken = |requests: &mut ClientRequests<'_>| {
        let due = [requests.take_left(), requests.take_left()];
        assert_eq!(requests.take_left(), None, "one PUT CANCEL an upload");
        due
    };
    core.tick(&mut requests, ended_us + 1, &1);
    assert_eq!(taken(&mut requests), both, "the first accepted datagram");
    refused_put(&mut core, &mut requests, 8);
    assert_eq!(taken(&mut requests), both, "one refused PUT");
    let (session, answer) = answer_to(&ended[0].1, SESSION);
    assert!(core.receive(&mut requests, session, &answer, ended_us + 2));
    refused_put(&mut core, &mut requests, 9);
    assert_eq!(
        taken(&mut requests),
        [both[1], None],
        "the owner's answer settled the first upload alone"
    );
}
