use crate::storage::EngineBudget;

use super::datagram::PeerId;
use super::frame::{Header, Kind, Status};
use super::get_retry_wait_tests::owner_poll as sent;
use super::requests::{RequestId, RequestTable};
use super::serve::{Answer, GetOutcome, Manifest, ReadEnd, ServeConfig, WireRequest};
use super::serve_tests::{CONFIG, Core, ack, get, payload, session};
use super::served::Request;
use super::session::Admitted;

type Chunk = Box<[u8]>;

const FRAGMENT: u64 = 8192;
const SPAN_US: u64 = 100_000;
const DEADLINE_US: u64 = 10_000_000;

fn core(replies: u32) -> Core<Chunk> {
    let config = ServeConfig {
        replies,
        max_wait_us: DEADLINE_US,
        ..CONFIG
    };
    let table = RequestTable::<Request<Chunk>>::new(4, 2, 2);
    Core::new(config, table, 2, 128, 0, 4, &mut EngineBudget::new(1 << 20))
        .expect("the core fits its budget")
}

fn asked(grant: u32) -> Header {
    Header {
        remaining_ms: 10_000,
        ..get(5, 0, grant)
    }
}

fn admitted(core: &mut Core<Chunk>, request: &Header) -> RequestId {
    let GetOutcome::Read { id, .. } = core.get(session(4), request, 0) else {
        panic!("premise: a new GET starts a read");
    };
    core.read_started(id);
    id
}

fn manifest(fragments: u64) -> Manifest {
    Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: (fragments * FRAGMENT) as u32,
    }
}

fn deliver_bytes(
    core: &mut Core<Chunk>,
    id: RequestId,
    of: u64,
    range: std::ops::Range<u64>,
    now_us: u64,
) {
    let bytes = payload((range.end - range.start) as usize).into();
    assert!(core.chunk(id, manifest(of), range, bytes, &[], now_us));
}

fn deliver(
    core: &mut Core<Chunk>,
    id: RequestId,
    of: u64,
    fragments: std::ops::Range<u64>,
    now_us: u64,
) {
    let range = fragments.start * FRAGMENT..fragments.end * FRAGMENT;
    deliver_bytes(core, id, of, range, now_us);
}

fn answer(core: &mut Core<Chunk>, id: RequestId, now_us: u64) -> Option<Answer> {
    core.serve.answer_read(&mut core.requests, id, now_us)
}

fn acked(
    core: &mut Core<Chunk>,
    request: &Header,
    (of, base, grant): (u64, u32, u32),
    now_us: u64,
) -> Option<RequestId> {
    let header = ack(request, &manifest(of), base, grant);
    core.serve
        .ack(&mut core.requests, session(4), &header, now_us)
}

const START: (Kind, u32) = (Kind::Start, 0);
const PARKED: (Kind, u32) = (Kind::Parked, 0);

fn data(index: u32) -> (Kind, u32) {
    (Kind::Data, index)
}

type Build = fn(&mut Core<Chunk>, &Header) -> (RequestId, Vec<(Kind, u32)>);

type State = (&'static str, u32, Build, Vec<(Kind, u32)>, Option<Answer>);

#[test]
fn a_request_draws_an_answer_only_while_it_waits_on_its_read() {
    let states: [State; 9] = [
        (
            "the first command is out",
            4,
            |core, request| (admitted(core, request), Vec::new()),
            vec![],
            Some(Answer::Queued),
        ),
        (
            "START is unacknowledged and no fragment is whole",
            4,
            |core, request| {
                let id = admitted(core, request);
                deliver_bytes(core, id, 4, 0..FRAGMENT / 2, 0);
                (id, sent(core, 0))
            },
            vec![START],
            None,
        ),
        (
            "a sent fragment is unacknowledged behind START's receipt",
            4,
            |core, request| {
                let id = admitted(core, request);
                deliver(core, id, 4, 0..2, 0);
                let frames = sent(core, 0);
                acked(core, request, (4, 1, 4), 0);
                (id, frames)
            },
            vec![START, data(0), data(1)],
            None,
        ),
        (
            "the next fragment is at the device",
            4,
            |core, request| {
                let id = admitted(core, request);
                deliver(core, id, 4, 0..2, 0);
                let frames = sent(core, 0);
                acked(core, request, (4, 2, 4), 0);
                (id, frames)
            },
            vec![START, data(0), data(1)],
            Some(Answer::Queued),
        ),
        (
            "the grant is spent and the next fragment is at the device",
            2,
            |core, request| {
                let id = admitted(core, request);
                deliver(core, id, 4, 0..2, 0);
                let frames = sent(core, 0);
                acked(core, request, (4, 2, 2), 0);
                (id, frames)
            },
            vec![START, data(0), data(1)],
            None,
        ),
        (
            "a granted fragment is retained and unsent",
            2,
            |core, request| {
                let id = admitted(core, request);
                deliver(core, id, 4, 0..3, 0);
                let frames = sent(core, 0);
                acked(core, request, (4, 2, 4), 0);
                (id, frames)
            },
            vec![START, data(0), data(1)],
            None,
        ),
        (
            "every fragment is acknowledged and the read's end is out",
            4,
            |core, request| {
                let id = admitted(core, request);
                deliver(core, id, 2, 0..2, 0);
                let frames = sent(core, 0);
                acked(core, request, (2, 2, 4), 0);
                (id, frames)
            },
            vec![START, data(0), data(1)],
            Some(Answer::Queued),
        ),
        (
            "the read completed",
            4,
            |core, request| {
                let id = admitted(core, request);
                deliver(core, id, 2, 0..2, 0);
                core.read_done(id, ReadEnd::Complete(manifest(2)), 0);
                let frames = sent(core, 0);
                acked(core, request, (2, 2, 4), 0);
                (id, frames)
            },
            vec![START, data(0), data(1)],
            None,
        ),
        (
            "the request ended",
            4,
            |core, request| {
                let id = admitted(core, request);
                let cancel = Header {
                    kind: Kind::Cancel,
                    ..*request
                };
                core.cancel(session(4), &cancel, 0);
                (id, Vec::new())
            },
            vec![],
            None,
        ),
    ];
    for (state, grant, build, staged, drawn) in states {
        let mut core = core(8);
        let request = asked(grant);
        let (id, frames) = build(&mut core, &request);
        assert_eq!(frames, staged, "premise: the frames staged where {state}");
        assert_eq!(
            answer(&mut core, id, SPAN_US),
            drawn,
            "the answer one span behind the request's progress where {state}"
        );
    }
}

fn waiting(core: &mut Core<Chunk>, request: &Header) -> RequestId {
    let id = admitted(core, request);
    deliver(core, id, 4, 0..2, 0);
    sent(core, 0);
    assert_eq!(acked(core, request, (4, 1, 4), 0), None);
    id
}

#[test]
fn a_requests_answers_are_a_span_behind_its_progress_and_its_last_answer() {
    let mut core = core(8);
    let request = asked(4);
    let id = waiting(&mut core, &request);
    assert_eq!(acked(&mut core, &request, (4, 2, 4), 50_000), None);
    let mut drawn = Vec::new();
    let mut probe = |core: &mut Core<Chunk>, grant: u32, now_us: u64| {
        let repeated = acked(core, &request, (4, 2, grant), now_us) == Some(id);
        let answer = answer(core, id, now_us);
        drawn.push((now_us, repeated, answer, sent(core, now_us)));
    };
    for now_us in [149_999, 150_000, 249_999, 250_000] {
        probe(&mut core, 4, now_us);
    }
    assert_eq!(acked(&mut core, &request, (4, 2, 5), 300_000), None);
    for now_us in [399_999, 400_000] {
        probe(&mut core, 5, now_us);
    }
    let parked = |now_us: u64, queued: bool| {
        if queued {
            (now_us, true, Some(Answer::Queued), vec![PARKED])
        } else {
            (now_us, true, None, Vec::new())
        }
    };
    assert_eq!(
        drawn,
        [
            parked(149_999, false),
            parked(150_000, true),
            parked(249_999, false),
            parked(250_000, true),
            parked(399_999, false),
            parked(400_000, true),
        ],
        "progress at 50 ms, the answers at 150 and 250 ms and a raised grant at 300 ms each start a span of 100 ms"
    );
}

#[test]
fn a_request_draws_its_last_answer_one_microsecond_ahead_of_its_deadline() {
    let drawn = [DEADLINE_US - 1, DEADLINE_US].map(|now_us| {
        let mut core = core(8);
        let request = asked(4);
        let id = waiting(&mut core, &request);
        assert_eq!(acked(&mut core, &request, (4, 2, 4), 0), None);
        let repeated = acked(&mut core, &request, (4, 2, 4), now_us) == Some(id);
        (
            repeated,
            answer(&mut core, id, now_us),
            sent(&mut core, now_us),
        )
    });
    assert_eq!(
        drawn,
        [
            (true, Some(Answer::Queued), vec![PARKED]),
            (true, None, Vec::new())
        ],
        "a request whose span stands open since its admission draws an answer just ahead of its deadline of 10 s and none at the deadline"
    );
}

#[test]
fn a_dropped_answer_leaves_the_span_open_and_a_queued_one_answers_later_frames() {
    let mut core = core(1);
    let request = asked(4);
    let id = admitted(&mut core, &request);
    let outside = Header {
        remaining_ms: 10_000,
        ..get(9, 0, 4)
    };
    assert!(matches!(
        core.get(session(4), &outside, SPAN_US),
        GetOutcome::Refused(_)
    ));
    let dropped = answer(&mut core, id, SPAN_US);
    let again = answer(&mut core, id, SPAN_US + 50);
    let refusal = sent(&mut core, SPAN_US + 50);
    let queued = answer(&mut core, id, SPAN_US + 100);
    let shared = answer(&mut core, id, 2 * SPAN_US + 100);
    let frames = sent(&mut core, 2 * SPAN_US + 100);
    let next = answer(&mut core, id, 2 * SPAN_US + 200);
    assert_eq!(
        (dropped, again, refusal, queued, shared, frames, next),
        (
            Some(Answer::Dropped),
            Some(Answer::Dropped),
            vec![(Kind::Error, 0)],
            Some(Answer::Queued),
            Some(Answer::Shared),
            vec![PARKED],
            Some(Answer::Queued),
        ),
        "a ring of one entry that holds a refusal drops the answer twice, takes it once the refusal left, and shares it with a frame a span later while it stays queued"
    );
}

#[test]
fn a_chunk_that_ends_the_wait_and_the_reads_end_empty_the_queued_answer() {
    let mut frames = Vec::new();
    for ends in [false, true] {
        let mut core = core(8);
        let request = asked(4);
        let id = admitted(&mut core, &request);
        if ends {
            deliver(&mut core, id, 2, 0..2, 0);
            sent(&mut core, 0);
            acked(&mut core, &request, (2, 2, 4), 0);
        }
        let queued = answer(&mut core, id, SPAN_US);
        if ends {
            core.read_done(id, ReadEnd::Complete(manifest(2)), SPAN_US);
        } else {
            deliver(&mut core, id, 1, 0..1, SPAN_US);
        }
        frames.push((queued, sent(&mut core, SPAN_US)));
    }
    assert_eq!(
        frames,
        [
            (Some(Answer::Queued), vec![START, data(0)]),
            (Some(Answer::Queued), vec![(Kind::Complete, 2)]),
        ],
        "the frames a chunk and the read's end bring leave with no PARKED frame ahead of them"
    );
}

#[test]
fn a_chunk_that_leaves_the_next_fragment_short_keeps_the_queued_answer() {
    let mut core = core(8);
    let request = asked(4);
    let id = waiting(&mut core, &request);
    assert_eq!(acked(&mut core, &request, (4, 2, 4), 0), None);
    let first = answer(&mut core, id, SPAN_US);
    deliver_bytes(&mut core, id, 4, 2 * FRAGMENT..2 * FRAGMENT + 4096, SPAN_US);
    let kept = sent(&mut core, SPAN_US);
    let second = answer(&mut core, id, 2 * SPAN_US);
    deliver_bytes(
        &mut core,
        id,
        4,
        2 * FRAGMENT + 4096..3 * FRAGMENT,
        2 * SPAN_US,
    );
    let emptied = sent(&mut core, 2 * SPAN_US);
    assert_eq!(
        (first, kept, second, emptied),
        (
            Some(Answer::Queued),
            vec![PARKED],
            Some(Answer::Queued),
            vec![data(2)]
        ),
        "half of the next fragment leaves the request waiting on its read with its answer queued, and the other half empties the next answer ahead of the fragment"
    );
}

#[test]
fn an_ack_names_its_request_only_where_it_moves_neither_base_nor_grant() {
    let mut core = core(8);
    let request = asked(2);
    let id = admitted(&mut core, &request);
    deliver(&mut core, id, 4, 0..2, 0);
    sent(&mut core, 0);
    let named = [(0, 2), (0, 2), (1, 2), (1, 3), (1, 3), (0, 3)]
        .map(|(base, grant)| acked(&mut core, &request, (4, base, grant), 0));
    assert_eq!(
        named,
        [None, Some(id), None, None, Some(id), None],
        "the ACK of START, its repeat, a raised base, a raised grant, its repeat, and a stale ACK"
    );
}

fn unretried() -> Core<Chunk> {
    let config = ServeConfig {
        attempts: 0,
        max_wait_us: DEADLINE_US,
        ..CONFIG
    };
    let table = RequestTable::<Request<Chunk>>::new(4, 2, 2);
    Core::new(config, table, 2, 128, 0, 4, &mut EngineBudget::new(1 << 20))
        .expect("the core fits its budget")
}

#[test]
fn a_read_that_resumes_behind_an_answer_waits_a_full_interval_for_each_receipt() {
    let mut core = unretried();
    let request = asked(4);
    let id = admitted(&mut core, &request);
    core.tick(149_000);
    let first = (answer(&mut core, id, 150_000), sent(&mut core, 150_000));
    core.chunk(
        id,
        manifest(4),
        0..2 * FRAGMENT,
        payload(2 * FRAGMENT as usize).into(),
        &[],
        200_000,
    );
    let started = sent(&mut core, 200_000);
    core.tick(200_999);
    let before_start_receipt = (core.is_ended(id), core.report().retries);
    acked(&mut core, &request, (4, 2, 4), 200_999);
    core.tick(300_000);
    let second = (answer(&mut core, id, 301_000), sent(&mut core, 301_000));
    core.chunk(
        id,
        manifest(4),
        2 * FRAGMENT..4 * FRAGMENT,
        payload(2 * FRAGMENT as usize).into(),
        &[],
        350_000,
    );
    let resumed = sent(&mut core, 350_000);
    core.tick(350_999);
    let before_data_receipt = (core.is_ended(id), core.report().retries);
    core.tick(351_000);
    let parked = (Some(Answer::Queued), vec![PARKED]);
    assert_eq!(
        (
            (first, started, before_start_receipt),
            (second, resumed, before_data_receipt),
            core.is_ended(id)
        ),
        (
            (parked.clone(), vec![START, data(0), data(1)], (false, 0)),
            (parked, vec![data(2), data(3)], (false, 0)),
            true
        ),
        "a read that resumes behind an answer starts its receipt's retry interval of 1 ms at the chunk that ends the wait, at START and at the first new fragment, and with no retry allowed the unanswered receipt ends the request one interval later"
    );
}

#[test]
fn a_chunk_behind_the_one_that_ended_the_wait_restarts_no_receipt_interval() {
    let mut core = unretried();
    let request = asked(4);
    let id = admitted(&mut core, &request);
    core.tick(149_000);
    let answered = answer(&mut core, id, 150_000);
    deliver(&mut core, id, 4, 0..2, 150_000);
    let started = sent(&mut core, 150_000);
    deliver(&mut core, id, 4, 2..4, 150_500);
    core.tick(150_999);
    let before = (core.is_ended(id), core.report().retries);
    core.tick(151_000);
    assert_eq!(
        (answered, started, before, core.is_ended(id)),
        (
            Some(Answer::Queued),
            vec![START, data(0), data(1)],
            (false, 0),
            true
        ),
        "a chunk that ends the wait in the microsecond of the answer starts START's receipt interval of 1 ms, and the read's next chunk half an interval later leaves it: with no retry allowed the unanswered START ends the request one interval behind the first chunk"
    );
}

/// A core of `peers` peers whose pacer holds `burst` tokens for a peer and
/// frees one in each millisecond.
fn paced_with(peers: u16, burst: u64) -> Core<Chunk> {
    let config = ServeConfig {
        rate_per_sec: 1_000,
        burst,
        max_wait_us: DEADLINE_US,
        ..CONFIG
    };
    let table = RequestTable::<Request<Chunk>>::new(4, peers, 2);
    let budget = &mut EngineBudget::new(1 << 20);
    Core::new(config, table, peers, 128, 0, 4, budget).expect("the core fits its budget")
}

/// [`paced_with`] a bucket of one token.
fn paced_among(peers: u16) -> Core<Chunk> {
    paced_with(peers, 1)
}

/// [`paced_with`] two peers and a bucket of `burst` tokens, with a GET of
/// four fragments of peer 0 admitted and its whole object delivered, so its
/// START and its fragments stand ready.
fn paced_under(burst: u64) -> (Core<Chunk>, Header) {
    let mut core = paced_with(2, burst);
    let request = asked(4);
    let id = admitted(&mut core, &request);
    deliver(&mut core, id, 4, 0..4, 0);
    (core, request)
}

/// [`paced_under`] a bucket of one token.
fn paced() -> (Core<Chunk>, Header) {
    paced_under(1)
}

/// Queues the PARKED answer of the wire request of table slot `slot` of
/// `peer` under the session's epoch, as the owner does for a GET frame of
/// a request it holds parked.
fn answer_for(core: &mut Core<Chunk>, peer: u16, slot: u16) -> Answer {
    let parked = get(slot, 0, 4);
    let asked = WireRequest {
        epoch: session(4).epoch,
        request: parked.request,
    };
    (core.serve).queue_parked(PeerId(peer), asked, parked.key)
}

/// [`answer_for`] another wire request of `peer` than its GET's.
fn answer_of(core: &mut Core<Chunk>, peer: u16) -> Answer {
    answer_for(core, peer, 6)
}

/// One poll at `now_us` whose send takes the first `take` frames of the
/// batch and leaves the rest: the frames the poll offered, by kind and
/// index.
fn offered(core: &mut Core<Chunk>, now_us: u64, take: usize) -> Vec<(Kind, u32)> {
    let mut offered = Vec::new();
    core.poll(now_us, 64, |frames| {
        offered.extend(frames.map(|out| (out.header.kind, out.header.index)));
        take
    });
    offered
}

/// [`answer_of`] for peer 0, the peer of [`paced`]'s GET.
fn parked_answer(core: &mut Core<Chunk>) -> Answer {
    answer_of(core, 0)
}

/// An answer and a request frame of one peer take its pacing tokens in
/// turn. The answer of a parked request is offered at each poll, one poll
/// a token. It takes the first token; the START that found none behind it
/// takes the second while the answer stands aside, still queued; the
/// fragment that found no token behind the START is owed nothing, so the
/// answer takes the third. An owner that kept a parked request's answer out
/// of the turn would send the answer at every poll, and one that owed every
/// held-back frame the next token would send no answer behind the first.
#[test]
fn a_parked_requests_answers_and_its_peers_request_frames_take_the_pacers_tokens_in_turn() {
    let (mut core, _) = paced();
    let mut polls = Vec::new();
    for poll in 0..8 {
        let queued = parked_answer(&mut core);
        polls.push((queued, sent(&mut core, poll * 1_000)));
    }
    let answer = |queued| (queued, vec![PARKED]);
    let frame = |frame| (Answer::Queued, vec![frame]);
    assert_eq!(
        polls,
        [
            answer(Answer::Queued),
            frame(START),
            answer(Answer::Shared),
            frame(data(0)),
            answer(Answer::Shared),
            frame(data(1)),
            answer(Answer::Shared),
            frame(data(2)),
        ],
        "under one pacing token a millisecond, with a parked request's answer queued at each poll and a read's START and fragments ready, the answer takes the first token and each later token goes to the one that did not take the token before it"
    );
}

/// A request frame that left on the turn it was owed and that the
/// transport left unsent is owed the peer's next token again: the poll
/// behind the refused one sends the START and not the answer that stands
/// queued, and the answer takes the token behind it. The START takes its
/// owed token behind an answer that stood aside for it in the first row,
/// and with no answer queued in the second, where the answer is queued
/// behind the refused poll. A core that dropped the turn at the refund
/// would send the answer first in both rows, and one that kept it only
/// behind an answer that stood aside would in the second.
#[test]
fn a_request_frame_that_the_transport_leaves_keeps_the_turn_it_was_owed() {
    for answer_ahead in [true, false] {
        let (mut core, _) = paced();
        let _ = parked_answer(&mut core);
        let first = sent(&mut core, 0);
        if answer_ahead {
            let _ = parked_answer(&mut core);
        }
        let mut left = Vec::new();
        let taken = core.poll(1_000, 64, |frames| {
            left.extend(frames.map(|out| (out.header.kind, out.header.index)));
            0
        });
        if !answer_ahead {
            let _ = parked_answer(&mut core);
        }
        let again = sent(&mut core, 1_000);
        let behind = sent(&mut core, 2_000);
        assert_eq!(
            (first, (left, taken), again, behind),
            (vec![PARKED], (vec![START], 0), vec![START], vec![PARKED]),
            "the START that was owed the second token and that the transport left goes out at the next poll ahead of the queued answer, which takes the token behind it; an answer queued ahead of the refused poll: {answer_ahead}"
        );
    }
}

/// An answer stands aside once, so a turn that no frame takes holds no
/// answer back. The GET whose START was owed the peer's next token is
/// cancelled, which ends it with no frame. The answer queued behind the
/// cancel stands aside at the next poll, where nothing leaves, and takes
/// the token at the poll behind it. A core whose mark stood until a request
/// frame spent a token would send that peer no answer again.
#[test]
fn an_answer_stands_aside_once_for_a_frame_that_went_away() {
    let (mut core, request) = paced();
    let _ = parked_answer(&mut core);
    let first = sent(&mut core, 0);
    let cancel = Header {
        kind: Kind::Cancel,
        status: Status::Cancelled as u16,
        ..request
    };
    core.cancel(session(4), &cancel, 0);
    let queued = parked_answer(&mut core);
    let aside = sent(&mut core, 1_000);
    let later = sent(&mut core, 1_000);
    assert_eq!(
        (first, queued, aside, later),
        (vec![PARKED], Answer::Queued, vec![], vec![PARKED]),
        "behind the cancel of the GET that was owed the token, the queued answer stands aside for one poll and leaves at the next"
    );
}

/// Another peer's reply staged behind an answer that stood aside brings no
/// reply round back to that answer ahead of the request frames. Each of
/// three peers has an answer queued at every poll, peers 0 and 1 have a
/// GET's frames ready, and the pacers free their tokens in the same polls.
/// The second poll starts at peer 0: the answers of peers 0 and 1 stand
/// aside, peer 2's answer is staged behind them, the reply rounds end
/// where they come back to peer 0, and each START takes its peer's token.
/// The tokens of peers 0 and 1 go to their answers and their request
/// frames in turn, whatever peer 2 sends. A core whose reply round came
/// back to the answers would send both at the second poll; one that ended
/// its rounds at the first answer that stood aside would send peer 2
/// nothing there; and one that ended them at the last such answer would
/// send peer 0's answer in the place of its START.
#[test]
fn another_peers_reply_takes_no_owed_token_back_for_the_answer_that_stood_aside() {
    let mut core = paced_among(3);
    for peer in 0..2 {
        let from = Admitted {
            peer: PeerId(peer),
            ..session(4)
        };
        let GetOutcome::Read { id, .. } = core.get(from, &asked(4), 0) else {
            panic!("premise: a new GET of peer {peer} starts a read");
        };
        core.read_started(id);
        deliver(&mut core, id, 4, 0..4, 0);
    }
    let mut polls = Vec::new();
    for poll in 0..4 {
        for peer in 0..3 {
            let _ = answer_of(&mut core, peer);
        }
        let mut sent = Vec::new();
        core.poll(poll * 1_000, 64, |frames| {
            frames
                .map(|out| sent.push((out.peer.0, out.header.kind)))
                .count()
        });
        polls.push(sent);
    }
    let answers = vec![(0, Kind::Parked), (1, Kind::Parked), (2, Kind::Parked)];
    assert_eq!(
        polls,
        [
            answers.clone(),
            vec![(2, Kind::Parked), (0, Kind::Start), (1, Kind::Start)],
            answers,
            vec![(2, Kind::Parked), (0, Kind::Data), (1, Kind::Data)],
        ],
        "each poll's frames by peer: the answers and the request frames of peers 0 and 1 take their tokens in turn beside peer 2's answers"
    );
}

/// One poll at `now_us` under a batch of `budget` frames, each of which the
/// send takes: the frames by peer and kind.
fn sent_among(core: &mut Core<Chunk>, now_us: u64, budget: usize) -> Vec<(u16, Kind)> {
    let mut sent = Vec::new();
    core.poll(now_us, budget, |frames| {
        frames
            .map(|out| sent.push((out.peer.0, out.header.kind)))
            .count()
    });
    sent
}

/// Behind an answer that stood aside, each other peer stages one reply at
/// most in that poll, also where it has tokens and queued replies for
/// more. Both buckets hold two tokens. The first poll sends two answers of
/// each peer, so peer 0's START finds no token and is owed the next, and
/// the reply cursor comes to stand at peer 0. Two milliseconds on, each
/// bucket is full again; an answer is queued for peer 0 and two for peer
/// 1, and the poll's batch holds two frames. Peer 0's answer stands aside,
/// one answer of peer 1 is staged, the reply rounds end where they come
/// back to peer 0, and the START takes the batch's second place. Peer 1's
/// second answer waits for the next poll, where it leaves with peer 0's.
/// A core that went on staging peer 1's replies behind the answer that
/// stood aside would fill the batch with them and leave the START out.
#[test]
fn behind_an_answer_that_stood_aside_another_peer_stages_one_reply_in_that_poll() {
    let (mut core, _) = paced_under(2);
    for peer in 0..2 {
        for slot in [6, 7] {
            let _ = answer_for(&mut core, peer, slot);
        }
    }
    let first = sent_among(&mut core, 0, 64);
    let _ = answer_of(&mut core, 0);
    let queued = [6, 7].map(|slot| answer_for(&mut core, 1, slot));
    let aside = sent_among(&mut core, 2_000, 2);
    let behind = sent_among(&mut core, 2_000, 64);
    let parked = |peer: u16| (peer, Kind::Parked);
    assert_eq!(
        (first, queued, aside, behind),
        (
            vec![parked(0), parked(1), parked(0), parked(1)],
            [Answer::Queued, Answer::Queued],
            vec![parked(1), (0, Kind::Start)],
            vec![parked(0), parked(1)],
        ),
        "with two tokens and two queued answers of peer 1 behind peer 0's answer that stands aside, the batch of two is one answer of peer 1 and peer 0's owed START; peer 1's second answer leaves at the next poll"
    );
}

/// The reply rounds end where they come back to the peer whose answer
/// stood aside, also over a peer with an empty ring. Of three peers, peers
/// 0 and 1 have an answer queued at each of the first two polls, peer 0
/// has a GET's frames ready, and peer 2's ring is empty. The second poll's
/// round starts at peer 2 and steps over its empty ring: peer 0's answer
/// stands aside, peer 1's is staged, and the round that steps over peer 2
/// again ends at peer 0, so the START takes peer 0's token. The cursor
/// stays where the round left it: at the third poll, with an answer queued
/// for each peer, peer 2's leaves first. A core that looked for the peer
/// that stood aside ahead of the step over an empty ring would stage peer
/// 0's answer in the place of its START, and one that moved the cursor to
/// that peer would send peer 0's answer first at the third poll.
#[test]
fn the_reply_rounds_end_at_the_peer_that_stood_aside_over_an_empty_ring() {
    let mut core = paced_among(3);
    let id = admitted_for(&mut core, 0);
    deliver(&mut core, id, 4, 0..4, 0);
    let polls = [(2, 0), (2, 1_000), (3, 2_000)].map(|(peers, now)| {
        for peer in 0..peers {
            let _ = answer_of(&mut core, peer);
        }
        sent_among(&mut core, now, 64)
    });
    let parked = |peer: u16| (peer, Kind::Parked);
    assert_eq!(
        polls,
        [
            vec![parked(0), parked(1)],
            vec![parked(1), (0, Kind::Start)],
            vec![parked(2), parked(0), parked(1)],
        ],
        "each poll's frames by peer: the second poll's reply round ends at peer 0 over peer 2's empty ring, and the third starts at peer 2"
    );
}

/// A reply of another kind spends its token ahead of an owed request frame
/// and leaves the frame owed. Behind the answer that took the first token,
/// a GET frame of the live request under another key draws a refusal, and
/// an answer is queued behind it. The refusal takes the second token, the
/// START the third while the answer stands aside, and the answer the
/// fourth. A core whose refusal ended the owed turn would send the answer
/// third and, with a refusal between every two answers, never the START.
#[test]
fn a_refusal_ahead_of_an_answer_leaves_the_request_frame_owed_its_token() {
    let (mut core, request) = paced();
    let _ = parked_answer(&mut core);
    let first = sent(&mut core, 0);
    let conflicting = Header {
        key: [8; 32],
        ..request
    };
    let refused = core.get(session(4), &conflicting, 0);
    let queued = parked_answer(&mut core);
    let polls = [1_000, 2_000, 3_000].map(|now| sent(&mut core, now));
    assert!(
        matches!(refused, GetOutcome::Refused(Status::ConflictingRequest))
            && queued == Answer::Queued,
        "premise: the ring queues a refusal and, behind it, an answer: {refused:?}, {queued:?}"
    );
    assert_eq!(
        (first, polls),
        (
            vec![PARKED],
            [vec![(Kind::Error, 0)], vec![START], vec![PARKED]]
        ),
        "the refusal takes the token behind the first answer, the owed START the next, and the queued answer the one behind it"
    );
}

/// A reply of another kind takes no part in the turn, so a request frame
/// that finds no token behind a refusal that came behind an answer is owed
/// the next token: the last token that an answer or a request frame took
/// was an answer's. The answer takes the first token while the GET has no
/// frame ready, and a refusal takes the second. The GET's object then
/// arrives and an answer is queued, and neither finds a token in that
/// millisecond. The START takes the third token while the answer stands
/// aside, and the answer the fourth. A core whose refusal ended the
/// answer's turn would owe the START nothing and send the answer third.
#[test]
fn a_request_frame_that_finds_no_token_behind_a_refusal_behind_an_answer_is_owed_the_next() {
    let mut core = paced_among(2);
    let request = asked(4);
    let id = admitted(&mut core, &request);
    let _ = parked_answer(&mut core);
    let first = sent(&mut core, 0);
    let conflicting = Header {
        key: [8; 32],
        ..request
    };
    let refused = core.get(session(4), &conflicting, 0);
    let second = sent(&mut core, 1_000);
    deliver(&mut core, id, 4, 0..4, 1_000);
    let queued = parked_answer(&mut core);
    let polls = [1_000, 2_000, 3_000].map(|now| sent(&mut core, now));
    assert!(
        matches!(refused, GetOutcome::Refused(Status::ConflictingRequest))
            && queued == Answer::Queued,
        "premise: the ring queues a refusal and, behind its send, an answer: {refused:?}, {queued:?}"
    );
    assert_eq!(
        (first, second, polls),
        (
            vec![PARKED],
            vec![(Kind::Error, 0)],
            [vec![], vec![START], vec![PARKED]]
        ),
        "behind the refusal's token neither the START nor the queued answer finds one; the START is owed the next token, since the refusal took no part in the turn the answer had taken, and the answer takes the one behind it"
    );
}

/// An answer and a refusal of one peer at every poll leave a ready request
/// frame its turn. The bucket holds two tokens and gains two between the
/// polls. At each poll an answer and, behind it, a refusal are queued, and
/// a GET's START stands ready throughout. At the first poll the answer and
/// the refusal take both tokens and the START finds none: it is owed the
/// next token, since the refusal takes no part in the turn. At the second
/// poll the answer stands aside and the START and a fragment take the
/// tokens; at the third the answer and the refusal leave again. A core
/// whose refusal ended the answer's turn would owe the START nothing at
/// any poll, and the answers and the refusals would take every token.
#[test]
fn an_answer_and_a_refusal_at_every_poll_leave_a_ready_request_frame_its_turn() {
    let (mut core, request) = paced_under(2);
    let conflicting = Header {
        key: [8; 32],
        ..request
    };
    let polls = [0, 2_000, 4_000].map(|now| {
        let queued = parked_answer(&mut core);
        let refused = core.get(session(4), &conflicting, now);
        assert!(
            matches!(refused, GetOutcome::Refused(Status::ConflictingRequest))
                && queued != Answer::Dropped,
            "premise: the ring queues an answer and, behind it, a refusal: {queued:?}, {refused:?}"
        );
        sent(&mut core, now)
    });
    let replies = vec![PARKED, (Kind::Error, 0)];
    assert_eq!(
        polls,
        [replies.clone(), vec![START, data(0)], replies],
        "with an answer and a refusal queued at each poll of two tokens, the START that stands ready leaves at the second poll"
    );
}

/// A turn for which an answer stood aside still stands behind a reply of
/// another kind. The GET that was owed the token is cancelled. The peer's
/// other GET stands as a parked one does, with no frame ready: its answer,
/// queued behind the cancel, stands aside once, with a refusal queued
/// behind it, and its wake then empties the answer, so the refusal takes
/// the token while the turn still reads as yielded. The woken GET's START
/// spends the peer's next token on that turn: the send leaves it, an
/// answer is queued, and the START goes out again ahead of the answer. A
/// core whose refusal ended the turn would owe the returned START nothing
/// and send the answer first. The case of a refusal ahead of an answer
/// holds the same for a turn that is owed and for which no answer has
/// stood aside.
#[test]
fn a_turn_an_answer_stood_aside_for_stands_behind_a_refusal() {
    let (mut core, request) = paced();
    let other = Header {
        remaining_ms: 10_000,
        ..get(7, 0, 4)
    };
    let id = admitted(&mut core, &other);
    let cancel = Header {
        kind: Kind::Cancel,
        status: Status::Cancelled as u16,
        ..request
    };
    let _ = parked_answer(&mut core);
    let first = sent(&mut core, 0);
    core.cancel(session(4), &cancel, 0);
    let of_other = WireRequest {
        epoch: session(4).epoch,
        request: other.request,
    };
    let answered = (core.serve).queue_parked(PeerId(0), of_other, other.key);
    let conflicting = Header {
        key: [8; 32],
        ..other
    };
    let refused = core.get(session(4), &conflicting, 0);
    let aside = sent(&mut core, 1_000);
    core.serve.woke(&mut core.requests, id, 1_000);
    let refusal = sent(&mut core, 1_000);
    deliver(&mut core, id, 4, 0..4, 1_000);
    let left = offered(&mut core, 2_000, 0);
    let queued = parked_answer(&mut core);
    let behind = [2_000, 3_000].map(|now| sent(&mut core, now));
    assert!(
        matches!(refused, GetOutcome::Refused(Status::ConflictingRequest))
            && (answered, queued) == (Answer::Queued, Answer::Queued),
        "premise: the ring queues the other GET's answer and a refusal behind it, and an answer behind the START the send left: {answered:?}, {refused:?}, {queued:?}"
    );
    assert_eq!(
        (first, aside, refusal, left, behind),
        (
            vec![PARKED],
            vec![],
            vec![(Kind::Error, 0)],
            vec![START],
            [vec![START], vec![PARKED]]
        ),
        "the refusal that takes the token behind the emptied answer leaves the yielded turn standing: the START that spends the next token and that the send leaves goes out again ahead of the answer queued behind it"
    );
}

/// A GET of four fragments of `peer` under the session's epoch, admitted
/// with its read started.
fn admitted_for(core: &mut Core<Chunk>, peer: u16) -> RequestId {
    let from = Admitted {
        peer: PeerId(peer),
        ..session(4)
    };
    let GetOutcome::Read { id, .. } = core.get(from, &asked(4), 0) else {
        panic!("premise: a new GET of peer {peer} starts a read");
    };
    core.read_started(id);
    id
}

/// One poll at `now_us` whose send takes the first frame of the batch and
/// leaves the rest: the frame the send took, by peer, kind and status.
fn taken_first(core: &mut Core<Chunk>, now_us: u64) -> Option<(u16, Kind, u16)> {
    let mut first = None;
    core.poll(now_us, 64, |frames| {
        first = frames
            .next()
            .map(|out| (out.peer.0, out.header.kind, out.header.status));
        1
    });
    first
}

/// A send that takes one frame a poll reaches a request frame that left on
/// the turn it was owed. Each peer has an answer queued at every poll, and
/// the pacers free their tokens in the same polls. Peer 0's answer takes
/// its first token and its START, or its ERROR, finds none behind it. From
/// the second poll on the batch is another peer's answer and, behind it,
/// that frame on its owed turn: the send takes the answer and leaves the
/// frame, which is owed again, so peer 0's own answer stands aside at the
/// next poll too. The poll behind a frame the send left on its owed turn
/// therefore stages requests first, from that frame on, and the send takes
/// it: the third frame the send takes is peer 0's START or ERROR, with its
/// status, and with two owed peers among three the third and the fourth
/// are their two STARTs. Behind the ERROR, which ends its request, peer 0's
/// answers leave again in their turn with the other peer's. A core that
/// kept the next poll's order as it was would give the send another peer's
/// answer first at every poll, and peer 0 would send neither its frame nor
/// an answer for as long as the send took one frame a poll.
#[test]
fn a_send_of_one_frame_a_poll_reaches_the_frame_that_left_on_its_owed_turn() {
    // The peers, whether peer 0's owed frame is an ERROR, and the polls observed.
    for (peers, error, polls) in [(2, false, 3), (2, true, 5), (3, false, 4)] {
        let mut core = paced_among(peers);
        for peer in 0..peers - 1 {
            let id = admitted_for(&mut core, peer);
            if error {
                core.read_refused(id, Status::Missing, 0);
            } else {
                deliver(&mut core, id, 4, 0..4, 0);
            }
        }
        let mut taken = Vec::new();
        for poll in 0..polls {
            for peer in 0..peers {
                let _ = answer_of(&mut core, peer);
            }
            taken.extend(taken_first(&mut core, poll * 1_000));
        }
        let parked = |peer| (peer, Kind::Parked, 0);
        let start = |peer| (peer, Kind::Start, 0);
        let expected = match (peers, error) {
            (2, false) => vec![parked(0), parked(1), start(0)],
            (2, true) => vec![
                parked(0),
                parked(1),
                (0, Kind::Error, Status::Missing as u16),
                parked(1),
                parked(0),
            ],
            // The second frame is an answer of peer 1 or of peer 2; the owed STARTs follow it.
            _ => vec![parked(0), taken[1], start(0), start(1)],
        };
        assert!(
            taken == expected && taken[1].1 == Kind::Parked,
            "with a send that takes one frame a poll, the frame that left on its owed turn is taken at the poll behind the one that left it, ahead of the other peers' answers: {peers} peers, an owed ERROR {error}: {taken:?}"
        );
    }
}

/// An answer that the send leaves gives no request frame a turn. The
/// answer takes the peer's one token and the START finds none behind it,
/// and the send then takes nothing: the token comes back and the turn with
/// it, so the poll behind the refused one offers the same answer first and
/// the START is owed the token behind the answer that left. A core that
/// kept the debt of an answer that never left would give the refunded
/// token to the START and send the answer one token late, at every refused
/// send again.
#[test]
fn an_answer_that_the_send_leaves_earns_no_request_frame_a_turn() {
    let (mut core, _) = paced();
    let _ = parked_answer(&mut core);
    let left = offered(&mut core, 0, 0);
    let again = sent(&mut core, 0);
    let queued = parked_answer(&mut core);
    let behind = [1_000, 2_000].map(|now| sent(&mut core, now));
    assert_eq!(
        (left, again, queued, behind),
        (
            vec![PARKED],
            vec![PARKED],
            Answer::Queued,
            [vec![START], vec![PARKED]]
        ),
        "the answer that the send left goes out at the next poll ahead of the START, which is owed the token behind it and takes it ahead of the answer queued next"
    );
}

/// The turn goes back over every frame of a peer that the send left, to
/// where it stood ahead of the oldest of them, and a debt behind an answer
/// that the send took stands. Two answers of the peer take the two tokens
/// of its bucket and the START finds none behind them. Where the send takes
/// the first answer and leaves the second, the START stays owed: the second
/// answer stands aside at the next poll, and the START takes the refunded
/// token. Where the send takes nothing, the turn stands as it did ahead of
/// the first answer: the next poll offers both answers again, and the START
/// takes the token behind them. A core that put back the turn of each
/// reply the send left would send the second answer ahead of the START in
/// the first row, and one that read the newest frame alone would send the
/// START ahead of both answers in the second.
#[test]
fn the_turn_goes_back_over_each_answer_the_send_leaves_and_stands_behind_one_it_took() {
    let rows = [
        (1, [vec![START], vec![PARKED]]),
        (0, [vec![PARKED, PARKED], vec![START]]),
    ];
    for (take, expected) in rows {
        let (mut core, _) = paced_under(2);
        let queued = [6, 7].map(|slot| answer_for(&mut core, 0, slot));
        let left = offered(&mut core, 0, take);
        let behind = [0, 1_000].map(|now| sent(&mut core, now));
        assert_eq!(
            (queued, left, behind),
            (
                [Answer::Queued, Answer::Queued],
                vec![PARKED, PARKED],
                expected
            ),
            "two answers of the peer spend its two tokens and the START finds none; the send takes {take} of them, and the next two polls show whose turn it is"
        );
    }
}

/// A request frame that staged behind an answer's token and that the send
/// left is owed the peer's next token. The bucket holds two tokens, an
/// answer is queued at every poll, a GET's frames stand ready, and the
/// send takes one frame a poll. Each poll that stages the answer first
/// stages a request frame behind it; the send takes the answer and leaves
/// the frame, which then leads the next poll's batch. The answers and the
/// request frames therefore leave in turn, one a poll. A core that owed
/// such a frame nothing would stage the next answer ahead of it at every
/// poll, and the send would take answers alone.
#[test]
fn a_request_frame_the_send_leaves_behind_an_answer_it_took_is_owed_the_next_token() {
    let (mut core, _) = paced_under(2);
    let mut taken = Vec::new();
    for poll in 0..6 {
        let _ = parked_answer(&mut core);
        taken.extend(offered(&mut core, poll * 1_000, 1).first().copied());
    }
    assert_eq!(
        taken,
        [PARKED, START, PARKED, data(0), PARKED, data(1)],
        "with two tokens a poll and a send that takes one frame, the answers and the GET's frames are taken in turn"
    );
}

/// A request frame that the send leaves and that was owed nothing gains no
/// turn. The START takes the peer's token with no answer sent before it,
/// and the send takes nothing. An answer queued behind the refused poll
/// takes the refunded token, and the START the token behind it. A core
/// that owed every returned request frame the next token would send the
/// START ahead of the answer.
#[test]
fn a_request_frame_the_send_leaves_that_was_owed_nothing_gains_no_turn() {
    let (mut core, _) = paced();
    let left = offered(&mut core, 0, 0);
    let queued = parked_answer(&mut core);
    let behind = [0, 1_000].map(|now| sent(&mut core, now));
    assert_eq!(
        (left, queued, behind),
        (vec![START], Answer::Queued, [vec![PARKED], vec![START]]),
        "the START that the send left on no owed turn waits behind the answer queued behind the refused poll"
    );
}
