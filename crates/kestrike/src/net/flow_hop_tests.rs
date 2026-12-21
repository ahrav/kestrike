//! A GET's resend rounds move its frames to another flow: the hop each core hands its transport with a frame, and
//! a GET's end over a path that lost one flow of the sender's source ports.
//!
//! The hop is a count the cores keep and the frames' headers do not carry: the native transport adds it to the
//! source port a header selects ([`crate::native::flow`]), and the simulated link, which has one queue to an end,
//! reads it only where a case loses a flow ([`Net::lose_flow`]).
//!
//! - On the owner, a request's first frames carry no hop; a retry from the base, a duplicate GET of the live
//!   request and a hole round each move the request's later fragments one hop further, and its START and COMPLETE
//!   with them only while no ACK has answered the START; a replay of a retained COMPLETE leaves with the low byte
//!   of the sequence of the frame that drew it.
//! - On the client, a GET's first frame carries no hop and a retry behind a GET that led its datagram one more; a
//!   GET that left packed behind another request's GET keeps its hop at its retry, since its datagram rode that
//!   request's flow.
//! - Over the link, a GET whose flow the path lost, toward the client or toward the owner, ends `Complete` with
//!   its object's bytes inside a tenth of the time the client's retries last, where every repeat on the lost flow
//!   would end it `Failed` behind them.

use std::cell::RefCell;
use std::rc::Rc;

use crate::storage::EngineBudget;
use crate::storage::owner_fixture::{arena, storage};

use super::client::SessionState;
use super::fetch::{Asked, FetchConfig, Outcome, Releases};
use super::fetch_tests::{Fetcher, SESSION};
use super::frame::{Header, Kind};
use super::link::{Faults, Net, network};
use super::owner_tests::{client, client_config, key, payload as object_bytes, pool, start};
use super::requests::RequestTable;
use super::serve::{GetOutcome, Manifest, ReadEnd, ServeConfig};
use super::serve_tests::{CONFIG, Core, ack, get, payload, session};
use super::served::Request;

type Chunk = Box<[u8]>;

/// The retry interval of both cores' cases, in microseconds.
const R: u64 = 1_000;

/// The frames the owner sends when polled at `now_us`, as kind, fragment index and hop.
fn owner_poll(core: &mut Core<Chunk>, now_us: u64) -> Vec<(Kind, u32, u8)> {
    let mut sent = Vec::new();
    core.poll(now_us, 64, |frames| {
        frames
            .map(|out| sent.push((out.header.kind, out.header.index, out.hop)))
            .count()
    });
    sent
}

/// An owner core serving one GET of a four-fragment object under a window of four, its read complete and nothing
/// polled; returns the core, the GET and the object's manifest.
fn serving() -> (Core<Chunk>, Header, Manifest) {
    let config = ServeConfig {
        retry_us: R,
        attempts: 8,
        ..CONFIG
    };
    let table = RequestTable::<Request<Chunk>>::new(4, 2, 2);
    let mut core = Core::new(config, table, 2, 128, 0, 4, &mut EngineBudget::new(1 << 20))
        .expect("the owner core fits its budget");
    let request = get(5, 0, 4);
    let GetOutcome::Read { id, .. } = core.get(session(4), &request, 0) else {
        panic!("premise: a new GET starts a read");
    };
    core.read_started(id);
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: 4 * 8192,
    };
    core.chunk(id, manifest, 0..4 * 8192, payload(4 * 8192).into(), &[], 0);
    core.read_done(id, ReadEnd::Complete(manifest), 0);
    (core, request, manifest)
}

const FIRST: [(Kind, u32, u8); 5] = [
    (Kind::Start, 0, 0),
    (Kind::Data, 0, 0),
    (Kind::Data, 1, 0),
    (Kind::Data, 2, 0),
    (Kind::Data, 3, 0),
];

/// An owner's first frames carry no hop, and each retry from the base sends the request's frames one hop further
/// than the retry before it.
#[test]
fn each_retry_of_an_owner_leaves_one_hop_further() {
    let (mut core, _, _) = serving();
    assert_eq!(owner_poll(&mut core, 0), FIRST, "the first sends");
    let mut now = 0;
    for (hop, wait) in [(1, R), (2, 2 * R), (3, 4 * R)] {
        now += wait;
        core.tick(now);
        let sent = owner_poll(&mut core, now);
        assert_eq!(
            sent,
            FIRST.map(|(kind, index, _)| (kind, index, hop)),
            "retry {hop} at {now} sends START and every fragment from the base with hop {hop}"
        );
    }
}

/// A duplicate GET of a live request whose START no ACK has answered starts a round from the base one hop
/// further, START and fragments alike, and the COMPLETE behind the round's ACK leaves where the round put the
/// START.
#[test]
fn a_duplicate_get_moves_its_live_request_one_hop_further() {
    let (mut core, request, manifest) = serving();
    assert_eq!(owner_poll(&mut core, 0), FIRST, "the first sends");
    assert!(
        matches!(core.get(session(4), &request, 300), GetOutcome::Duplicate),
        "premise: the same GET again is a duplicate of the live request"
    );
    assert_eq!(
        owner_poll(&mut core, 300),
        FIRST.map(|(kind, index, _)| (kind, index, 1)),
        "the round a duplicate starts leaves with hop 1"
    );
    core.ack(session(4), &ack(&request, &manifest, 4, 8), 400);
    assert_eq!(
        owner_poll(&mut core, 400),
        [(Kind::Complete, 4, 1)],
        "the COMPLETE behind the round's ACK leaves on the flow that carried the round"
    );
}

/// A hole round moves its request's fragments one hop further: the hole's resend leaves with hop 1. The mask's
/// ACK answered the START, so the COMPLETE keeps the flow the START arrived on.
#[test]
fn a_hole_round_moves_its_request_one_hop_further() {
    let (mut core, request, manifest) = serving();
    assert_eq!(owner_poll(&mut core, 0), FIRST, "the first sends");
    // The client holds fragments 1 to 3 and misses fragment 0: the mask's bits name the three above the base.
    let gap = Header {
        offset: 0b111,
        ..ack(&request, &manifest, 0, 4)
    };
    core.ack(session(4), &gap, 600);
    assert_eq!(
        owner_poll(&mut core, 600),
        [(Kind::Data, 0, 1)],
        "the hole round resends the base's fragment alone, one hop further"
    );
    core.ack(session(4), &ack(&request, &manifest, 4, 8), 700);
    assert_eq!(
        owner_poll(&mut core, 700),
        [(Kind::Complete, 4, 0)],
        "the COMPLETE leaves with no hop"
    );
}

/// A retry behind an acknowledged START moves the fragments one hop further and leaves the COMPLETE with none:
/// the ACK showed that the flow of the START carries, so a stripe's lost flow does not move the COMPLETE off it.
#[test]
fn a_retry_behind_an_acknowledged_start_moves_the_fragments_alone() {
    let (mut core, request, manifest) = serving();
    assert_eq!(owner_poll(&mut core, 0), FIRST, "the first sends");
    // The client holds the START and no fragment: its ACK names the base it had and the grant it gave.
    core.ack(session(4), &ack(&request, &manifest, 0, 4), 100);
    assert_eq!(
        owner_poll(&mut core, 100),
        [],
        "an ACK of the START alone draws no frame"
    );
    core.tick(100 + R);
    assert_eq!(
        owner_poll(&mut core, 100 + R),
        [
            (Kind::Data, 0, 1),
            (Kind::Data, 1, 1),
            (Kind::Data, 2, 1),
            (Kind::Data, 3, 1)
        ],
        "the retry one interval behind the ACK resends the fragments one hop further and no START"
    );
    core.ack(session(4), &ack(&request, &manifest, 4, 8), 200 + R);
    assert_eq!(
        owner_poll(&mut core, 200 + R),
        [(Kind::Complete, 4, 0)],
        "the COMPLETE leaves with no hop"
    );
}

/// A final ACK of an ended request draws a replay of its COMPLETE that leaves with the low byte of the ACK's
/// sequence, so the replays a client's resends draw leave on changing flows.
#[test]
fn a_replayed_complete_leaves_with_the_hop_of_its_asking_frame_s_sequence() {
    let (mut core, request, manifest) = serving();
    assert_eq!(owner_poll(&mut core, 0), FIRST, "the first sends");
    let last = ack(&request, &manifest, 4, 8);
    core.ack(session(4), &last, 100);
    assert_eq!(
        owner_poll(&mut core, 100),
        [(Kind::Complete, 4, 0)],
        "the COMPLETE of a request that made no resend round carries no hop"
    );
    for sequence in [0x0102, 0x0103, 0x02ff] {
        let again = Header { sequence, ..last };
        core.ack(session(4), &again, 200);
        assert_eq!(
            owner_poll(&mut core, 200),
            [(Kind::Complete, 4, sequence as u8)],
            "the replay a final ACK of sequence {sequence:#x} draws"
        );
    }
}

/// What a client's polls from `from_us` to `until_us` sent, as kind, wire slot and hop, with each poll's frames
/// counted as taken in one datagram where they are GETs.
fn client_polls(client: &mut Fetcher<'_>, from_us: u64, until_us: u64) -> Vec<(Kind, u16, u8)> {
    let mut sent = Vec::new();
    let mut now = from_us;
    while now <= until_us {
        client.tick(now);
        let mut asked: Vec<Asked> = Vec::new();
        client.poll(now, 8, |ask| {
            sent.push((ask.header.kind, (ask.header.request >> 48) as u16, ask.hop));
            if ask.header.kind == Kind::Get {
                asked.push(Asked::from(&ask));
            }
            true
        });
        if !asked.is_empty() {
            client.core.taken(&mut client.requests, &asked, now);
        }
        now += 250;
    }
    sent
}

/// A GET that led its datagram leaves one hop further at each retry; a GET packed behind it rode the leader's flow
/// and keeps its own hop.
#[test]
fn a_get_retry_hops_where_its_get_led_its_datagram_and_not_where_it_followed() {
    let releases =
        Releases::new(4, &mut EngineBudget::new(1 << 20)).expect("the releases fit their budget");
    let config = FetchConfig {
        retry_us: R,
        attempts: 8,
        window: 4,
        boxes: 8,
    };
    let mut client = Fetcher::new(
        config,
        RequestTable::new(4, 1, 4),
        &releases,
        &mut EngineBudget::new(1 << 24),
    )
    .expect("the client core fits its budget");
    for name in [1u8, 2] {
        client
            .fetch(SESSION, [name; 32], 64, 1 << 20, 0, 1_000_000)
            .expect("a free slot");
    }
    // Both GETs leave in the poll at 0 as one datagram that slot 0's GET leads; their retries fall due at R and
    // again 2R later.
    let sent = client_polls(&mut client, 0, 3 * R);
    assert_eq!(
        sent,
        [
            (Kind::Get, 0, 0),
            (Kind::Get, 1, 0),
            (Kind::Get, 0, 1),
            (Kind::Get, 1, 0),
            (Kind::Get, 0, 2),
            (Kind::Get, 1, 0),
        ],
        "the leading GET's retries leave with hops 1 and 2, and the GET packed behind it with none"
    );
}

/// Source ports of the end whose flow a case's path loses.
const PORTS: u16 = 4;

/// One GET of a five-fragment object over a path that lost, toward end `toward`, the flow of wire slot 0, which the
/// GET takes: returns its outcome, its bytes, the object's bytes, the time from its start to its end in
/// microseconds, and how many datagrams the path lost.
fn get_over_a_lost_flow(toward: usize) -> (Option<Outcome>, Vec<u8>, Vec<u8>, u64, u64) {
    let object = object_bytes(40_000, 31);
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 5, [Faults::default(); 2]);
    let (mut owner, control) = start(
        &storage,
        &buffers,
        &receive,
        &[(key(1), 10, &object)],
        vec![owner_end],
    );
    let mut client = client(0, &client_pool, &releases, client_end);
    client.session(0);
    let nets: [Rc<RefCell<Net<'_>>>; 1] = [net];
    let refs: Vec<_> = nets.iter().collect();
    let mut turn = 0;
    while client.state() != SessionState::Active {
        super::oracle_endpoint_tests::turn_both(
            &mut [&mut client],
            &mut [(&mut owner, &control)],
            &refs,
            turn,
        );
        turn += 1;
        assert!(turn < 5_000, "premise: the session opens");
    }
    nets[0].borrow_mut().lose_flow(toward, Some((PORTS, 0)));
    let lost_before = nets[0].borrow().report(toward).lost;
    let began = turn;
    let id = client
        .get(key(1), 64, 1 << 20, turn * 100, 5_000_000)
        .unwrap();
    assert_eq!(
        client.get_wire(id).map(|wire| wire >> 48),
        Some(0),
        "premise: the GET takes wire slot 0, whose flow the path lost"
    );
    let mut bytes = Vec::new();
    while client.outcome(id).is_none() {
        super::oracle_endpoint_tests::turn_both(
            &mut [&mut client],
            &mut [(&mut owner, &control)],
            &refs,
            turn,
        );
        turn += 1;
        while let Some(fragment) = client.take(id) {
            bytes.extend_from_slice(fragment.bytes());
        }
        assert!(turn - began < 100_000, "the GET ends");
    }
    let lost = nets[0].borrow().report(toward).lost - lost_before;
    (
        client.outcome(id),
        bytes,
        object,
        (turn - began) * 100,
        lost,
    )
}

/// The time a client's retries last with no answer under the fixtures' configuration, in microseconds: the waits
/// behind the GET and behind each of its resends, the first three doubling.
fn ladder_us() -> u64 {
    let fetch = client_config(0).fetch;
    (0..=fetch.attempts)
        .map(|retry| fetch.retry_us << retry.min(3))
        .sum()
}

/// A GET whose replies' flow the path lost ends `Complete` with its object's bytes: the owner's resend round
/// leaves on another flow. Every repeat on the lost flow would end the GET `Failed` behind the client's retries.
#[test]
fn a_get_completes_over_a_path_that_lost_its_flow_toward_the_client() {
    let (outcome, bytes, object, us, lost) = get_over_a_lost_flow(0);
    assert!(lost > 0, "premise: the path lost the GET's first replies");
    assert_eq!(outcome, Some(Outcome::Complete));
    assert_eq!(bytes, object, "the one version's bytes");
    assert!(
        us < ladder_us() / 10,
        "the GET ended {us} us behind its start, inside a tenth of the {} us its client's retries last",
        ladder_us()
    );
}

/// A GET whose own frames' flow the path lost ends `Complete` with its object's bytes: the client's retry leaves on
/// another flow, and its ACKs follow it there.
#[test]
fn a_get_completes_over_a_path_that_lost_its_flow_toward_the_owner() {
    let (outcome, bytes, object, us, lost) = get_over_a_lost_flow(1);
    assert!(lost > 0, "premise: the path lost the GET's first frame");
    assert_eq!(outcome, Some(Outcome::Complete));
    assert_eq!(bytes, object, "the one version's bytes");
    assert!(
        us < ladder_us() / 10,
        "the GET ended {us} us behind its start, inside a tenth of the {} us its client's retries last",
        ladder_us()
    );
}
