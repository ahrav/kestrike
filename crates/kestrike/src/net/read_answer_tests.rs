use crate::storage::{Crc32c, EngineBudget};

use super::datagram::PeerId;
use super::fetch::{FetchConfig, Releases};
use super::fetch_tests::{SESSION, deliver_at, hit_for, last_sent, limited};
use super::frame::{Header, Kind, Status};
use super::get_retry_wait_tests::owner_poll as sent;
use super::pace::Shaper;
use super::packet::test_pool;
use super::requests::{RequestId, RequestTable};
use super::serve::{Answer, GetOutcome, Manifest, ReadEnd, ServeConfig, WireRequest, header};
use super::serve_tests::{CONFIG, Core, ack, get, payload, session};
use super::served::Request;
use super::session::Admitted;

type Chunk = Box<[u8]>;

const FRAGMENT: u64 = 8192;
const SPAN_US: u64 = 100_000;
const DEADLINE_US: u64 = 10_000_000;

fn core(replies: u32, attempts: u32) -> Core<Chunk> {
    let config = ServeConfig {
        replies,
        attempts,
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

fn deliver_open(core: &mut Core<Chunk>, id: RequestId, of: u64, now_us: u64) {
    let bytes = payload((of * FRAGMENT) as usize).into();
    assert!(core.chunk_open(id, manifest(of), 0..of * FRAGMENT, bytes, &[], now_us));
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
            "no fragment is whole",
            4,
            |core, request| {
                let id = admitted(core, request);
                deliver_bytes(core, id, 4, 0..FRAGMENT / 2, 0);
                (id, sent(core, 0))
            },
            vec![],
            Some(Answer::Queued),
        ),
        (
            "a sent fragment is unacknowledged",
            4,
            |core, request| {
                let id = admitted(core, request);
                deliver(core, id, 4, 0..2, 0);
                let frames = sent(core, 0);
                acked(core, request, (4, 1, 4), 0);
                (id, frames)
            },
            vec![data(0), data(1)],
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
            vec![data(0), data(1)],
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
            vec![data(0), data(1)],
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
            vec![data(0), data(1)],
            None,
        ),
        (
            "the last fragment is retained and the read's end is out",
            4,
            |core, request| {
                let id = admitted(core, request);
                deliver_open(core, id, 2, 0);
                let frames = sent(core, 0);
                acked(core, request, (2, 1, 4), 0);
                (id, frames)
            },
            vec![data(0)],
            Some(Answer::Queued),
        ),
        (
            "the read completed and its last fragment is unsent",
            4,
            |core, request| {
                let id = admitted(core, request);
                deliver_open(core, id, 2, 0);
                let frames = sent(core, 0);
                acked(core, request, (2, 1, 4), 0);
                core.read_done(id, ReadEnd::Complete(manifest(2)), 0);
                (id, frames)
            },
            vec![data(0)],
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
        let mut core = core(8, CONFIG.attempts);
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
    let mut core = core(8, CONFIG.attempts);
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
        let mut core = core(8, CONFIG.attempts);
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
    let mut core = core(1, CONFIG.attempts);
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
        let mut core = core(8, CONFIG.attempts);
        let request = asked(4);
        let id = admitted(&mut core, &request);
        if ends {
            deliver_open(&mut core, id, 2, 0);
            sent(&mut core, 0);
            acked(&mut core, &request, (2, 1, 4), 0);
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
            (Some(Answer::Queued), vec![data(0)]),
            (Some(Answer::Queued), vec![data(1)]),
        ],
        "the frames a chunk and the read's end bring leave with no PARKED frame ahead of them"
    );
}

#[test]
fn a_chunk_that_leaves_the_next_fragment_short_keeps_the_queued_answer() {
    let mut core = core(8, CONFIG.attempts);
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
    let mut core = core(8, CONFIG.attempts);
    let request = asked(2);
    let id = admitted(&mut core, &request);
    deliver(&mut core, id, 4, 0..2, 0);
    sent(&mut core, 0);
    let named = [(0, 2), (0, 2), (1, 2), (1, 3), (1, 3), (0, 3)]
        .map(|(base, grant)| acked(&mut core, &request, (4, base, grant), 0));
    assert_eq!(
        named,
        [Some(id), Some(id), None, None, Some(id), None],
        "an ACK of base 0, its repeat, a raised base, a raised grant, its repeat, and a stale ACK"
    );
}

/// The frames a poll at `now_us` offers under a batch of `budget` frames, and how many of them its sender takes: all of them, or none.
fn offered(
    core: &mut Core<Chunk>,
    now_us: u64,
    budget: usize,
    takes: bool,
) -> (Vec<(Kind, u32)>, usize) {
    let mut offered = Vec::new();
    let taken = core.poll(now_us, budget, |frames| {
        let count = frames
            .map(|out| offered.push((out.header.kind, out.header.index)))
            .count();
        if takes { count } else { 0 }
    });
    (offered, taken)
}

#[test]
fn a_read_that_resumes_behind_an_answer_waits_a_full_interval_for_each_receipt() {
    let mut core = core(CONFIG.replies, 0);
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
    let before_first_receipt = (core.is_ended(id), core.report().retries);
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
            (first, started, before_first_receipt),
            (second, resumed, before_data_receipt),
            core.is_ended(id)
        ),
        (
            (parked.clone(), vec![data(0), data(1)], (false, 0)),
            (parked, vec![data(2), data(3)], (false, 0)),
            true
        ),
        "a read that resumes behind an answer starts its receipt's retry interval of 1 ms at the chunk that ends the wait, at its first fragment and at the first new fragment, and with no retry allowed the unanswered receipt ends the request one interval later"
    );
}

#[test]
fn a_chunk_behind_the_one_that_ended_the_wait_restarts_no_receipt_interval() {
    let mut core = core(CONFIG.replies, 0);
    let request = asked(4);
    let id = admitted(&mut core, &request);
    core.tick(149_000);
    let answered = answer(&mut core, id, 150_000);
    deliver(&mut core, id, 4, 0..2, 150_000);
    let started = sent(&mut core, 150_000);
    deliver(&mut core, id, 4, 2..4, 150_500);
    let later = sent(&mut core, 150_500);
    core.tick(150_999);
    let before = (core.is_ended(id), core.report().retries);
    core.tick(151_000);
    assert_eq!(
        (answered, started, later, before, core.is_ended(id)),
        (
            Some(Answer::Queued),
            vec![data(0), data(1)],
            vec![data(2), data(3)],
            (false, 0),
            true
        ),
        "the first fragments' first send starts their receipt interval of 1 ms, here in the poll of the chunk that ends the wait in the microsecond of the answer, and the read's next chunk half an interval later, whose fragments go out in its own poll beside the unacknowledged ones, leaves that interval: with no retry allowed the unanswered fragments end the request one interval behind their send"
    );
}

/// A GET that waits on its read, draws an answer at 150 ms and takes the first `first_bytes` bytes of its four fragments at 200 ms, under a grant of all four.
fn answered(core: &mut Core<Chunk>, first_bytes: u64) -> (Header, RequestId) {
    let request = asked(4);
    let id = admitted(core, &request);
    core.tick(149_000);
    assert_eq!(
        (answer(core, id, 150_000), sent(core, 150_000)),
        (Some(Answer::Queued), vec![PARKED]),
        "premise: the GET waits on its read and draws an answer at 150 ms"
    );
    deliver_bytes(core, id, 4, 0..first_bytes, 200_000);
    (request, id)
}

#[test]
fn an_answered_first_fragment_held_behind_its_chunk_waits_a_full_interval_from_its_send() {
    let mut core = core(CONFIG.replies, 0);
    let (_, id) = answered(&mut core, 2 * FRAGMENT);
    let started = offered(&mut core, 200_400, 1, true);
    let beside = sent(&mut core, 200_800);
    core.tick(201_000);
    let behind_chunk = core.is_ended(id);
    core.tick(201_399);
    let behind_send = core.is_ended(id);
    core.tick(201_400);
    assert_eq!(
        (
            started,
            beside,
            behind_chunk,
            behind_send,
            core.is_ended(id)
        ),
        ((vec![data(0)], 1), vec![data(1)], false, false, true),
        "a first fragment that goes out alone 400 us behind the chunk that ended the wait starts its receipt's retry interval of 1 ms at its send, and the fragment that first goes out 400 us behind it, beside the unacknowledged one, leaves that interval: with no retry allowed the request is live one interval behind the chunk and ends one interval behind the first send"
    );
}

#[test]
fn an_answered_first_fragment_held_across_an_interval_charges_no_retry_ahead_of_its_send() {
    let mut core = core(CONFIG.replies, 1);
    let (_, id) = answered(&mut core, 2 * FRAGMENT);
    let left_out = offered(&mut core, 200_000, 64, false);
    core.tick(201_000);
    core.tick(201_499);
    let held = (core.is_ended(id), core.report().retries);
    let started = sent(&mut core, 201_500);
    core.tick(202_499);
    let behind_send = (core.is_ended(id), core.report().retries);
    core.tick(202_500);
    let retried = (core.is_ended(id), core.report().retries);
    core.tick(204_499);
    let allowed = core.is_ended(id);
    core.tick(204_500);
    assert_eq!(
        (
            left_out,
            held,
            started,
            behind_send,
            retried,
            (allowed, core.is_ended(id))
        ),
        (
            (vec![data(0), data(1)], 0),
            (false, 0),
            vec![data(0), data(1)],
            (false, 0),
            (false, 1),
            (false, true)
        ),
        "fragments that the sender leaves out of the chunk's poll and that are held for 1.5 ms behind the chunk that ended the wait are charged no retry ahead of their send under an interval of 1 ms: the one retry the owner allows is counted one interval behind the send at 201,500, and the request ends two intervals behind that retry"
    );
}

#[test]
fn a_fragment_held_behind_the_chunk_that_ended_the_wait_waits_a_full_interval_from_its_send() {
    let mut core = core(CONFIG.replies, 0);
    let (request, id) = answered(&mut core, 2 * FRAGMENT);
    let started = sent(&mut core, 200_000);
    acked(&mut core, &request, (4, 2, 4), 200_999);
    core.tick(300_000);
    let second = (answer(&mut core, id, 301_000), sent(&mut core, 301_000));
    deliver(&mut core, id, 4, 2..4, 350_000);
    let left_out = offered(&mut core, 350_200, 1, false);
    let resumed = offered(&mut core, 350_400, 1, true);
    let beside = sent(&mut core, 350_800);
    core.tick(351_000);
    let behind_chunk = core.is_ended(id);
    core.tick(351_399);
    let behind_send = core.is_ended(id);
    core.tick(351_400);
    assert_eq!(
        (
            started,
            second,
            (left_out, resumed, beside),
            behind_chunk,
            behind_send,
            core.is_ended(id)
        ),
        (
            vec![data(0), data(1)],
            (Some(Answer::Queued), vec![PARKED]),
            ((vec![data(2)], 0), (vec![data(2)], 1), vec![data(3)]),
            false,
            false,
            true
        ),
        "a first new fragment that the sender leaves out 200 us behind the chunk that ended the wait and takes 200 us later starts its receipt's retry interval of 1 ms at its send, and the fragment that first goes out 400 us behind it, beside the unacknowledged one, leaves that interval"
    );
}

#[test]
fn a_duplicate_that_stages_a_sent_fragment_again_moves_no_retry() {
    let mut core = core(CONFIG.replies, 0);
    let (request, id) = answered(&mut core, FRAGMENT);
    let started = sent(&mut core, 200_400);
    let duplicate = core.get(session(4), &request, 200_900);
    let again = sent(&mut core, 200_900);
    core.tick(201_399);
    let behind_send = core.is_ended(id);
    core.tick(201_400);
    assert_eq!(
        (started, duplicate, again, behind_send, core.is_ended(id)),
        (
            vec![data(0)],
            GetOutcome::Duplicate,
            vec![data(0)],
            false,
            true
        ),
        "a duplicate GET stages again a fragment that went out with no retry counted, and the second send moves no retry: with no retry allowed the unanswered fragment ends the request one interval of 1 ms behind its first send"
    );
}

#[test]
fn a_first_fragment_sent_at_a_time_behind_the_chunk_that_ended_the_wait_counts_from_the_chunk() {
    let mut core = core(CONFIG.replies, 0);
    let (_, id) = answered(&mut core, 2 * FRAGMENT);
    let started = sent(&mut core, 199_500);
    core.check_indexes();
    core.tick(200_500);
    let behind_send = core.is_ended(id);
    core.tick(200_999);
    let ahead = core.is_ended(id);
    core.tick(201_000);
    assert_eq!(
        (started, behind_send, ahead, core.is_ended(id)),
        (vec![data(0), data(1)], false, false, true),
        "fragments first sent by a poll at 199,500 behind the chunk that ended the wait at 200,000 start their receipt's retry interval of 1 ms no earlier than the chunk: with no retry allowed the request is live at 200,500 and at 200,999 and ends at 201,000"
    );
}

#[test]
fn a_fragment_sent_at_a_time_behind_the_chunk_that_ended_the_wait_counts_from_the_chunk() {
    let mut core = core(CONFIG.replies, 0);
    let request = asked(4);
    let id = admitted(&mut core, &request);
    deliver(&mut core, id, 4, 0..2, 0);
    let started = sent(&mut core, 0);
    acked(&mut core, &request, (4, 2, 4), 500);
    core.tick(149_000);
    let second = (answer(&mut core, id, 150_000), sent(&mut core, 150_000));
    deliver(&mut core, id, 4, 2..4, 200_000);
    let resumed = sent(&mut core, 199_500);
    core.check_indexes();
    core.tick(200_500);
    let behind_send = core.is_ended(id);
    core.tick(200_999);
    let ahead = core.is_ended(id);
    core.tick(201_000);
    assert_eq!(
        (
            started,
            second,
            resumed,
            behind_send,
            ahead,
            core.is_ended(id)
        ),
        (
            vec![data(0), data(1)],
            (Some(Answer::Queued), vec![PARKED]),
            vec![data(2), data(3)],
            false,
            false,
            true
        ),
        "a first new fragment first sent by a poll at 199,500 behind the chunk that ended the wait at 200,000 starts its receipt's retry interval of 1 ms no earlier than the chunk: with no retry allowed the request is live at 200,500 and at 200,999 and ends at 201,000"
    );
}

/// The time at which a client at the default retry settings gives a GET of four fragments up, where it receives the first two at `first_us`, the owner's answer at `answer_us` if one comes, and nothing else.
fn given_up(first_us: u64, answer_us: Option<u64>) -> u64 {
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let pool = test_pool(8, 2).unwrap();
    let (retry_us, attempts) = (FetchConfig::DEFAULT_RETRY_US, FetchConfig::DEFAULT_ATTEMPTS);
    let mut client = limited(&releases, retry_us, attempts);
    let id = client
        .fetch(SESSION, [9; 32], 1 << 10, 1 << 20, 0, DEADLINE_US)
        .unwrap();
    let get = last_sent(&mut client, 0);
    for now_us in (0..DEADLINE_US).step_by(500) {
        if now_us == first_us {
            let hit = hit_for(&get, 4 * FRAGMENT);
            for index in 0..2 {
                deliver_at(
                    &mut client,
                    &pool,
                    Crc32c::detect(),
                    SESSION,
                    &hit,
                    index,
                    now_us,
                );
            }
        }
        if Some(now_us) == answer_us {
            client.parked(SESSION, &header(Kind::Parked, get.request, get.key));
        }
        client.tick(now_us);
        client.poll(now_us, 4, |_| true);
        if client.outcome(id).is_some() {
            return now_us;
        }
    }
    panic!("the client waits to its deadline");
}

/// The client gives a silent owner up 693 ms behind the first window: 31 waits of 3 ms, 6 ms, 12 ms and 28 times 24 ms. The owner's answer comes 100.5 ms behind that window, where the client's sixth retry went out at 93 ms. It gives the retries back and leaves the wait at 24 ms, so the client then asks for 31 waits of 24 ms behind that retry.
#[test]
fn a_hit_of_two_windows_whose_second_read_is_slow_draws_its_answer_inside_the_client_s_ladder() {
    let mut core = core(CONFIG.replies, 0);
    let request = asked(4);
    let id = admitted(&mut core, &request);
    deliver(&mut core, id, 4, 0..2, 50_000);
    let (first_send_us, answer_us) = (149_000_u64, 249_500_u64);
    let first_window = sent(&mut core, first_send_us);
    acked(&mut core, &request, (4, 2, 4), 149_500);
    let early = answer(&mut core, id, answer_us - 1);
    let due = (answer(&mut core, id, answer_us), sent(&mut core, answer_us));
    assert_eq!(
        (first_window, early, due),
        (
            vec![data(0), data(1)],
            None,
            (Some(Answer::Queued), vec![PARKED])
        ),
        "the first window leaves 99 ms behind its chunk, its ACK moves the progress time to 149,500, and the owner answers the wait on the second read one spacing of 100 ms behind that ACK"
    );
    let silent_us = given_up(first_send_us, None);
    assert_eq!(silent_us, 149_000 + 693_000);
    assert!(answer_us < silent_us, "the client still asks at the answer");
    assert_eq!(given_up(first_send_us, Some(answer_us)), 242_000 + 744_000);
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
/// fragments stand ready.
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
fn offered_taking(core: &mut Core<Chunk>, now_us: u64, take: usize) -> Vec<(Kind, u32)> {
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
/// a token. It takes the first token; the first fragment that found none behind it
/// takes the second while the answer stands aside, still queued; the
/// second fragment that found no token behind the first is owed nothing, so the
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
            frame(data(0)),
            answer(Answer::Shared),
            frame(data(1)),
            answer(Answer::Shared),
            frame(data(2)),
            answer(Answer::Shared),
            frame(data(3)),
        ],
        "under one pacing token a millisecond, with a parked request's answer queued at each poll and a read's fragments ready, the answer takes the first token and each later token goes to the one that did not take the token before it"
    );
}

/// A request frame that left on the turn it was owed and that the
/// transport left unsent is owed the peer's next token again: the poll
/// behind the refused one sends the first fragment and not the answer that stands
/// queued, and the answer takes the token behind it. The first fragment takes its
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
            (
                vec![PARKED],
                (vec![data(0)], 0),
                vec![data(0)],
                vec![PARKED]
            ),
            "the first fragment that was owed the second token and that the transport left goes out at the next poll ahead of the queued answer, which takes the token behind it; an answer queued ahead of the refused poll: {answer_ahead}"
        );
    }
}

/// An answer stands aside once, so a turn that no frame takes holds no
/// answer back. The GET whose first fragment was owed the peer's next token is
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
/// where they come back to peer 0, and each GET's first fragment takes its
/// peer's token.
/// The tokens of peers 0 and 1 go to their answers and their request
/// frames in turn, whatever peer 2 sends. A core whose reply round came
/// back to the answers would send both at the second poll; one that ended
/// its rounds at the first answer that stood aside would send peer 2
/// nothing there; and one that ended them at the last such answer would
/// send peer 0's answer in the place of its first fragment.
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
            vec![(2, Kind::Parked), (0, Kind::Data), (1, Kind::Data)],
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
/// each peer, so peer 0's first fragment finds no token and is owed the next, and
/// the reply cursor comes to stand at peer 0. Two milliseconds on, each
/// bucket is full again; an answer is queued for peer 0 and two for peer
/// 1, and the poll's batch holds two frames. Peer 0's answer stands aside,
/// one answer of peer 1 is staged, the reply rounds end where they come
/// back to peer 0, and the first fragment takes the batch's second place. Peer 1's
/// second answer waits for the next poll, where it leaves with peer 0's.
/// A core that went on staging peer 1's replies behind the answer that
/// stood aside would fill the batch with them and leave the first fragment out.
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
            vec![parked(1), (0, Kind::Data)],
            vec![parked(0), parked(1)],
        ),
        "with two tokens and two queued answers of peer 1 behind peer 0's answer that stands aside, the batch of two is one answer of peer 1 and peer 0's owed first fragment; peer 1's second answer leaves at the next poll"
    );
}

/// The reply rounds end where they come back to the peer whose answer
/// stood aside, also over a peer with an empty ring. Of three peers, peers
/// 0 and 1 have an answer queued at each of the first two polls, peer 0
/// has a GET's frames ready, and peer 2's ring is empty. The second poll's
/// round starts at peer 2 and steps over its empty ring: peer 0's answer
/// stands aside, peer 1's is staged, and the round that steps over peer 2
/// again ends at peer 0, so the first fragment takes peer 0's token. The cursor
/// stays where the round left it: at the third poll, with an answer queued
/// for each peer, peer 2's leaves first. A core that looked for the peer
/// that stood aside ahead of the step over an empty ring would stage peer
/// 0's answer in the place of its first fragment, and one that moved the cursor to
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
            vec![parked(1), (0, Kind::Data)],
            vec![parked(2), parked(0), parked(1)],
        ],
        "each poll's frames by peer: the second poll's reply round ends at peer 0 over peer 2's empty ring, and the third starts at peer 2"
    );
}

/// A reply of another kind spends its token ahead of an owed request frame
/// and leaves the frame owed. Behind the answer that took the first token,
/// a GET frame of the live request under another key draws a refusal, and
/// an answer is queued behind it. The refusal takes the second token, the
/// first fragment the third while the answer stands aside, and the answer the
/// fourth. A core whose refusal ended the owed turn would send the answer
/// third and, with a refusal between every two answers, never the first fragment.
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
            [vec![(Kind::Error, 0)], vec![data(0)], vec![PARKED]]
        ),
        "the refusal takes the token behind the first answer, the owed first fragment the next, and the queued answer the one behind it"
    );
}

/// A reply of another kind takes no part in the turn, so a request frame
/// that finds no token behind a refusal that came behind an answer is owed
/// the next token: the last token that an answer or a request frame took
/// was an answer's. The answer takes the first token while the GET has no
/// frame ready, and a refusal takes the second. The GET's object then
/// arrives and an answer is queued, and neither finds a token in that
/// millisecond. The first fragment takes the third token while the answer stands
/// aside, and the answer the fourth. A core whose refusal ended the
/// answer's turn would owe the first fragment nothing and send the answer third.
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
            [vec![], vec![data(0)], vec![PARKED]]
        ),
        "behind the refusal's token neither the first fragment nor the queued answer finds one; the first fragment is owed the next token, since the refusal took no part in the turn the answer had taken, and the answer takes the one behind it"
    );
}

/// An answer and a refusal of one peer at every poll leave a ready request
/// frame its turn. The bucket holds two tokens and gains two between the
/// polls. At each poll an answer and, behind it, a refusal are queued, and
/// a GET's first fragment stands ready throughout. At the first poll the answer and
/// the refusal take both tokens and the first fragment finds none: it is owed the
/// next token, since the refusal takes no part in the turn. At the second
/// poll the answer stands aside and the first two fragments take the
/// tokens; at the third the answer and the refusal leave again. A core
/// whose refusal ended the answer's turn would owe the first fragment nothing at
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
        [replies.clone(), vec![data(0), data(1)], replies],
        "with an answer and a refusal queued at each poll of two tokens, the first fragment that stands ready leaves at the second poll"
    );
}

/// A turn for which an answer stood aside still stands behind a reply of
/// another kind. The GET that was owed the token is cancelled. The peer's
/// other GET stands as a parked one does, with no frame ready: its answer,
/// queued behind the cancel, stands aside once, with a refusal queued
/// behind it, and its wake then empties the answer, so the refusal takes
/// the token while the turn still reads as yielded. The woken GET's first fragment
/// spends the peer's next token on that turn: the send leaves it, an
/// answer is queued, and the first fragment goes out again ahead of the answer. A
/// core whose refusal ended the turn would owe the returned first fragment nothing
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
    let left = offered_taking(&mut core, 2_000, 0);
    let queued = parked_answer(&mut core);
    let behind = [2_000, 3_000].map(|now| sent(&mut core, now));
    assert!(
        matches!(refused, GetOutcome::Refused(Status::ConflictingRequest))
            && (answered, queued) == (Answer::Queued, Answer::Queued),
        "premise: the ring queues the other GET's answer and a refusal behind it, and an answer behind the first fragment the send left: {answered:?}, {refused:?}, {queued:?}"
    );
    assert_eq!(
        (first, aside, refusal, left, behind),
        (
            vec![PARKED],
            vec![],
            vec![(Kind::Error, 0)],
            vec![data(0)],
            [vec![data(0)], vec![PARKED]]
        ),
        "the refusal that takes the token behind the emptied answer leaves the yielded turn standing: the first fragment that spends the next token and that the send leaves goes out again ahead of the answer queued behind it"
    );
}

/// A refusal that the send leaves does not put the turn back behind an
/// answer that stood aside. Two answers take the peer's two tokens and the
/// first fragment finds none behind them, so it is owed the next token;
/// its GET is then cancelled. The peer's other GET stands as a parked one
/// does, with no frame ready: a refusal is queued for it and an answer
/// behind the refusal. The next poll finds two tokens: the refusal takes
/// one and leaves the turn owed, the answer stands aside, once, and the
/// send takes nothing. The refusal comes back, and the turn stays as the
/// answer left it, so the poll behind it offers the refusal and the
/// answer. A core that put the turn back as it stood ahead of the refusal
/// would have the answer stand aside again behind every refused send.
#[test]
fn a_refusal_the_send_leaves_leaves_the_turn_as_an_answer_behind_it_left_it() {
    let (mut core, request) = paced_under(2);
    let other = Header {
        remaining_ms: 10_000,
        ..get(7, 0, 4)
    };
    let _ = admitted(&mut core, &other);
    let answered = [6, 5].map(|slot| answer_for(&mut core, 0, slot));
    let first = sent(&mut core, 0);
    let cancel = Header {
        kind: Kind::Cancel,
        status: Status::Cancelled as u16,
        ..request
    };
    core.cancel(session(4), &cancel, 0);
    let conflicting = Header {
        key: [8; 32],
        ..other
    };
    let refused = core.get(session(4), &conflicting, 0);
    let queued = parked_answer(&mut core);
    let left = offered_taking(&mut core, 2_000, 0);
    let again = sent(&mut core, 2_000);
    assert!(
        matches!(refused, GetOutcome::Refused(Status::ConflictingRequest))
            && (answered, queued) == ([Answer::Queued; 2], Answer::Queued),
        "premise: two answers are queued ahead of the first poll, and a refusal and an answer behind it: {answered:?}, {refused:?}, {queued:?}"
    );
    assert_eq!(
        (first, left, again),
        (
            vec![PARKED, PARKED],
            vec![(Kind::Error, 0)],
            vec![(Kind::Error, 0), PARKED]
        ),
        "the refusal that the send left comes back with the turn as the answer that stood aside behind it left it, so that answer takes the second token at the next poll"
    );
}

/// A refusal that the send leaves does not end the turn of a request
/// frame that stands ready and owed. An answer takes the peer's one token
/// and the first fragment finds none behind it, so it is owed the next. A
/// GET frame of the live request under another key then draws a refusal,
/// which takes the next token while the fragment stays owed, and the send
/// takes nothing. An answer is queued behind the refused poll. The refusal
/// goes out at the next poll, the first fragment takes the token behind
/// it while the answer stands aside, and the answer the one behind that.
/// A core whose returned refusal cleared the turn would owe the fragment
/// nothing and send the answer ahead of it.
#[test]
fn a_refusal_the_send_leaves_leaves_a_ready_request_frame_owed_its_token() {
    let (mut core, request) = paced();
    let _ = parked_answer(&mut core);
    let first = sent(&mut core, 0);
    let conflicting = Header {
        key: [8; 32],
        ..request
    };
    let refused = core.get(session(4), &conflicting, 0);
    let left = offered_taking(&mut core, 1_000, 0);
    let queued = parked_answer(&mut core);
    let behind = [1_000, 2_000, 3_000].map(|now| sent(&mut core, now));
    assert!(
        matches!(refused, GetOutcome::Refused(Status::ConflictingRequest))
            && queued == Answer::Queued,
        "premise: the ring queues a refusal and, behind the refused poll, an answer: {refused:?}, {queued:?}"
    );
    assert_eq!(
        (first, left, behind),
        (
            vec![PARKED],
            vec![(Kind::Error, 0)],
            [vec![(Kind::Error, 0)], vec![data(0)], vec![PARKED]]
        ),
        "behind the refusal that the send left and then took, the owed first fragment takes the next token ahead of the answer queued behind the refused poll"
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
/// leaves the rest: the frame the send took, by peer, kind, index and
/// status.
fn taken_first(core: &mut Core<Chunk>, now_us: u64) -> Option<(u16, Kind, u32, u16)> {
    let mut first = None;
    core.poll(now_us, 64, |frames| {
        first = frames.next().map(|out| {
            (
                out.peer.0,
                out.header.kind,
                out.header.index,
                out.header.status,
            )
        });
        1
    });
    first
}

/// A send that takes one frame a poll reaches a request frame that left on
/// the turn it was owed. Each peer has an answer queued at every poll, and
/// the pacers free their tokens in the same polls. Peer 0's answer takes
/// its first token and its first fragment, or its ERROR, finds none behind it. From
/// the second poll on the batch is another peer's answer and, behind it,
/// that frame on its owed turn: the send takes the answer and leaves the
/// frame, which is owed again, so peer 0's own answer stands aside at the
/// next poll too. The poll behind a frame the send left on its owed turn
/// therefore stages requests first, from that frame on, and the send takes
/// it: the third frame the send takes is peer 0's first fragment or ERROR, with its
/// index and status, and with two owed peers among three the third and the fourth
/// are their two first fragments. The second frame is peer 1's answer in
/// each row: the send left it at the first poll, so the reply rounds of
/// the second start at its ring. Behind the ERROR, which ends its request, peer 0's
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
        let parked = |peer| (peer, Kind::Parked, 0, 0);
        let first = |peer| (peer, Kind::Data, 0, 0);
        let expected = match (peers, error) {
            (2, false) => vec![parked(0), parked(1), first(0)],
            (2, true) => vec![
                parked(0),
                parked(1),
                (0, Kind::Error, 0, Status::Missing as u16),
                parked(1),
                parked(0),
            ],
            _ => vec![parked(0), parked(1), first(0), first(1)],
        };
        assert_eq!(
            taken, expected,
            "with a send that takes one frame a poll, the frame that left on its owed turn is taken at the poll behind the one that left it, ahead of the other peers' answers: {peers} peers, an owed ERROR {error}: {taken:?}"
        );
    }
}

/// An answer that the send leaves gives no request frame a turn. The
/// answer takes the peer's one token and the first fragment finds none behind it,
/// and the send then takes nothing: the token comes back and the turn with
/// it, so the poll behind the refused one offers the same answer first and
/// the first fragment is owed the token behind the answer that left. A core that
/// kept the debt of an answer that never left would give the refunded
/// token to the first fragment and send the answer one token late, at every refused
/// send again.
#[test]
fn an_answer_that_the_send_leaves_earns_no_request_frame_a_turn() {
    let (mut core, _) = paced();
    let _ = parked_answer(&mut core);
    let left = offered_taking(&mut core, 0, 0);
    let again = sent(&mut core, 0);
    let queued = parked_answer(&mut core);
    let behind = [1_000, 2_000].map(|now| sent(&mut core, now));
    assert_eq!(
        (left, again, queued, behind),
        (
            vec![PARKED],
            vec![PARKED],
            Answer::Queued,
            [vec![data(0)], vec![PARKED]]
        ),
        "the answer that the send left goes out at the next poll ahead of the first fragment, which is owed the token behind it and takes it ahead of the answer queued next"
    );
}

/// An answer of a waiting read that the send leaves gives no request frame
/// a turn, as a PARKED answer of a parked GET does not. The peer's other
/// GET waits on its read with no fragment delivered, and one span behind
/// its admission its answer takes
/// the peer's one token; the first fragment of the GET that stands ready
/// finds none behind it, and the send takes nothing. The token comes back
/// and the turn with it, so the next poll offers the same answer first,
/// and the first fragment is owed the token behind the answer that left.
/// A core that put the turn back for an answer of a parked GET alone
/// would give the refunded token to the first fragment.
#[test]
fn an_answer_of_a_waiting_read_that_the_send_leaves_earns_no_request_frame_a_turn() {
    let (mut core, _) = paced();
    let other = Header {
        remaining_ms: 10_000,
        ..get(7, 0, 4)
    };
    let waiting = admitted(&mut core, &other);
    let answered = answer(&mut core, waiting, SPAN_US);
    let left = offered_taking(&mut core, SPAN_US, 0);
    let again = sent(&mut core, SPAN_US);
    let queued = parked_answer(&mut core);
    let behind = [SPAN_US + 1_000, SPAN_US + 2_000].map(|now| sent(&mut core, now));
    assert_eq!(
        (answered, left, again, queued, behind),
        (
            Some(Answer::Queued),
            vec![PARKED],
            vec![PARKED],
            Answer::Queued,
            [vec![data(0)], vec![PARKED]]
        ),
        "the waiting read's answer that the send left goes out at the next poll ahead of the first fragment, which is owed the token behind it and takes it ahead of the answer queued next"
    );
}

/// The turn goes back over every frame of a peer that the send left, to
/// where it stood ahead of the oldest of them, and a debt behind an answer
/// that the send took stands. Two answers of the peer take the two tokens
/// of its bucket and the first fragment finds none behind them. Where the send takes
/// the first answer and leaves the second, the first fragment stays owed: the second
/// answer stands aside at the next poll, and the first fragment takes the refunded
/// token. Where the send takes nothing, the turn stands as it did ahead of
/// the first answer: the next poll offers both answers again, and the first fragment
/// takes the token behind them. A core that put back the turn of each
/// reply the send left would send the second answer ahead of the first fragment in
/// the first row, and one that read the newest frame alone would send the
/// first fragment ahead of both answers in the second.
#[test]
fn the_turn_goes_back_over_each_answer_the_send_leaves_and_stands_behind_one_it_took() {
    let rows = [
        (1, [vec![data(0)], vec![PARKED]]),
        (0, [vec![PARKED, PARKED], vec![data(0)]]),
    ];
    for (take, expected) in rows {
        let (mut core, _) = paced_under(2);
        let queued = [6, 7].map(|slot| answer_for(&mut core, 0, slot));
        let left = offered_taking(&mut core, 0, take);
        let behind = [0, 1_000].map(|now| sent(&mut core, now));
        assert_eq!(
            (queued, left, behind),
            (
                [Answer::Queued, Answer::Queued],
                vec![PARKED, PARKED],
                expected
            ),
            "two answers of the peer spend its two tokens and the first fragment finds none; the send takes {take} of them, and the next two polls show whose turn it is"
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
        taken.extend(offered_taking(&mut core, poll * 1_000, 1).first().copied());
    }
    assert_eq!(
        taken,
        [PARKED, data(0), PARKED, data(1), PARKED, data(2)],
        "with two tokens a poll and a send that takes one frame, the answers and the GET's frames are taken in turn"
    );
}

/// A request frame that the send leaves behind an answer it left too earns
/// no turn and does not lead the next poll. The bucket holds two tokens:
/// the answer takes the first and the first fragment the second, behind
/// the answer's token, and the send takes nothing. Both tokens come back
/// and the turn goes back with the answer, to where it stood ahead of it,
/// so the next poll offers the answer and the first fragment again, in
/// that order. A core that had the next poll stage requests first behind
/// every returned frame that had staged behind an answer's token would
/// offer the first two fragments there, and the answer that never left
/// would wait behind them.
#[test]
fn a_request_frame_the_send_leaves_behind_an_answer_it_left_too_does_not_lead_the_next_poll() {
    let (mut core, _) = paced_under(2);
    let queued = parked_answer(&mut core);
    let left = offered_taking(&mut core, 0, 0);
    let again = sent(&mut core, 0);
    assert_eq!(
        (queued, left, again),
        (Answer::Queued, vec![PARKED, data(0)], vec![PARKED, data(0)]),
        "the send took neither the answer nor the first fragment behind it, so the next poll stages replies first again and offers both in the same order"
    );
}

/// The debt behind an earlier answer stands where the send leaves a later
/// answer and the frame behind it. The bucket holds two tokens. An answer
/// takes a token while the GET has no fragment ready, so the turn stands
/// answered. The object then arrives and a second answer is queued: the
/// next poll offers that answer and the first fragment behind it, and the
/// send takes nothing. The second answer never left, but the first did and
/// no request frame has had a token since, so the first fragment is owed
/// the next token: the poll behind the refused one stages requests first
/// and offers the first two fragments, and the answer leaves at the poll
/// behind that. A core that put the turn back with every answer the send
/// left would offer the answer and the first fragment again.
#[test]
fn a_frame_the_send_leaves_with_its_answer_is_owed_the_token_behind_an_earlier_answer() {
    let mut core = paced_with(2, 2);
    let id = admitted(&mut core, &asked(4));
    let _ = parked_answer(&mut core);
    let earlier = sent(&mut core, 0);
    deliver(&mut core, id, 4, 0..4, 1_000);
    let queued = parked_answer(&mut core);
    let left = offered_taking(&mut core, 1_000, 0);
    let behind = [1_000, 2_000].map(|now| sent(&mut core, now));
    assert_eq!(
        (earlier, queued, left, behind),
        (
            vec![PARKED],
            Answer::Queued,
            vec![PARKED, data(0)],
            [vec![data(0), data(1)], vec![PARKED]]
        ),
        "behind an answer that left in an earlier poll, the first fragment that the send left with a later answer is owed the next token and leads the next poll"
    );
}

/// An answer that the send leaves with the frame behind it leaves at the
/// next poll, ahead of that frame, beside another peer's answers. Peer 0
/// has an answer queued at every poll; peer 1 has one answer and a GET's
/// fragments ready; each bucket holds two tokens and the send takes one
/// frame a poll. The first poll offers peer 0's answer, peer 1's answer
/// and peer 1's first fragment, and the send takes peer 0's answer. Peer
/// 1's answer never left, so its first fragment is owed nothing and the
/// second poll stages replies first, from peer 1's ring: the send takes
/// peer 1's answer. Behind that answer the first fragment is owed the
/// token, so the third poll stages requests first and the send takes the
/// fragment. From the fourth poll on the send takes peer 0's answer, which
/// each poll stages first, and peer 1's further fragments, which are owed
/// nothing, wait behind it: the base branch's order under a send of one
/// frame a poll. A core that had the second poll stage requests first would
/// give the send peer 1's fragments, one a poll, and peer 1's answer would
/// leave in none of the eight polls.
#[test]
fn an_answer_the_send_leaves_beside_its_frame_is_taken_next_ahead_of_that_frame() {
    let mut core = paced_with(2, 2);
    let id = admitted_for(&mut core, 1);
    deliver(&mut core, id, 4, 0..4, 0);
    let queued = answer_of(&mut core, 1);
    let mut taken = Vec::new();
    for poll in 0..8 {
        let _ = answer_of(&mut core, 0);
        taken.extend(taken_first(&mut core, poll * 1_000));
    }
    let parked = |peer| (peer, Kind::Parked, 0, 0);
    let mut expected = vec![parked(0), parked(1), (1, Kind::Data, 0, 0)];
    expected.extend([parked(0); 5]);
    assert_eq!(
        (queued, taken),
        (Answer::Queued, expected),
        "with two tokens a peer and a send that takes one frame a poll, peer 1's answer that the send left is taken at the second poll and its first fragment at the third"
    );
}

/// A request frame that the send leaves and that was owed nothing gains no
/// turn. The first fragment takes the peer's token with no answer sent before it,
/// and the send takes nothing. An answer queued behind the refused poll
/// takes the refunded token, and the first fragment the token behind it. A core
/// that owed every returned request frame the next token would send the
/// first fragment ahead of the answer.
#[test]
fn a_request_frame_the_send_leaves_that_was_owed_nothing_gains_no_turn() {
    let (mut core, _) = paced();
    let left = offered_taking(&mut core, 0, 0);
    let queued = parked_answer(&mut core);
    let behind = [0, 1_000].map(|now| sent(&mut core, now));
    assert_eq!(
        (left, queued, behind),
        (vec![data(0)], Answer::Queued, [vec![PARKED], vec![data(0)]]),
        "the first fragment that the send left on no owed turn waits behind the answer queued behind the refused poll"
    );
}

/// One poll of replies alone at `now_us` under a batch of four frames, each
/// of which the send takes: the frames, by kind and index.
fn replies_alone(core: &mut Core<Chunk>, now_us: u64) -> Vec<(Kind, u32)> {
    let mut sent = Vec::new();
    (core.serve).poll_replies(&mut core.requests, now_us, 4, |frames| {
        frames
            .map(|out| sent.push((out.header.kind, out.header.index)))
            .count()
    });
    sent
}

/// A poll of replies alone leaves the owed turn standing. The owner sends
/// queued replies ahead of its receive in a turn that published a fill, and
/// that poll has no request round. Here each millisecond brings one token,
/// one such poll and then a poll with both rounds, with an answer queued
/// ahead of each pair and a GET's four fragments ready. The first answer
/// leaves in the poll of replies alone and the first fragment finds no
/// token behind it. At the next token the answer stands aside in both
/// polls of the pair, and the fragment that is owed the token takes it in
/// the second. The answers and the fragments therefore leave in turn, as
/// they do with no poll of replies alone. A core whose turn passed to the
/// answer in the poll of replies alone would send an answer at every pair
/// and no fragment in any of the eight.
#[test]
fn a_poll_of_replies_alone_leaves_the_request_frame_owed_its_token() {
    let (mut core, _) = paced();
    let pairs = [0, 1, 2, 3, 4, 5, 6, 7].map(|pair| {
        let _ = parked_answer(&mut core);
        let alone = replies_alone(&mut core, pair * 1_000);
        (alone, sent(&mut core, pair * 1_000))
    });
    let answer = || (vec![PARKED], vec![]);
    let fragment = |index| (vec![], vec![data(index)]);
    assert_eq!(
        pairs,
        [
            answer(),
            fragment(0),
            answer(),
            fragment(1),
            answer(),
            fragment(2),
            answer(),
            fragment(3),
        ],
        "with a poll of replies alone ahead of each poll of both rounds, the answers take every second token there and the fragments the others"
    );
}

/// A short read's owed fragment that the send leaves comes back behind a
/// longer read's fragment that came back with it. The core is shaped, so a
/// read of one fragment stages in a pass ahead of the data round once a
/// longer read has sent a frame. Peer 0's read is of one fragment and peer
/// 1's of four; the answers of peers 0 and 2 are queued at every poll, and
/// each millisecond brings one token of each peer. The first poll sends
/// both answers and the longer read's first fragment, and the short read's
/// finds no token behind its peer's answer. At the next token that answer
/// stands aside, and the owed fragment stages in the pass, ahead of the
/// longer read's second. The send takes peer 2's answer and leaves both.
/// An unsent frame of the data round leads the next poll, so the longer
/// read's fragment is taken first there and the owed one at the poll
/// behind it, ahead of its peer's answer, which waits throughout. A core
/// that led the next poll with the short read's fragment would put it ahead
/// of the longer read's.
#[test]
fn a_short_reads_owed_fragment_comes_back_behind_the_longer_reads_that_came_back_with_it() {
    let start_us = Shaper::CONTROL_US;
    let mut core = paced_among(3);
    core.control(0, Some(0));
    core.control(start_us, Some(1));
    let longer = admitted_for(&mut core, 1);
    deliver(&mut core, longer, 4, 0..4, start_us);
    let short = admitted_for(&mut core, 0);
    deliver(&mut core, short, 1, 0..1, start_us);
    // Each poll's time behind the start, and the frames of its batch that the send takes.
    let polls = [(0, 3), (1_000, 1), (1_000, 1), (1_000, 1)].map(|(behind_us, take)| {
        for peer in [0, 2] {
            let _ = answer_of(&mut core, peer);
        }
        let mut offered = Vec::new();
        let taken = core.poll(start_us + behind_us, 64, |frames| {
            offered.extend(frames.map(|out| (out.peer.0, out.header.kind, out.header.index)));
            take
        });
        (offered, taken)
    });
    let parked = |peer| (peer, Kind::Parked, 0);
    let fragment = |peer, index| (peer, Kind::Data, index);
    assert_eq!(
        polls,
        [
            (vec![parked(0), parked(2), fragment(1, 0)], 3),
            (vec![parked(2), fragment(0, 0), fragment(1, 1)], 1),
            (vec![fragment(1, 1), fragment(0, 0)], 1),
            (vec![fragment(0, 0)], 1),
        ],
        "each poll's frames by peer and the count the send takes: the owed fragment of the short read stages ahead of the longer read's second, comes back with it, stands behind it in the next poll and leaves in the one after"
    );
}

/// While other peers' frames fill each batch ahead of it, a request frame
/// that is owed its peer's token gets none, and its peer's answers go on
/// leaving. Four peers have a GET of four fragments ready, peer 0 has an
/// answer queued at every poll, and each poll's batch holds two frames and
/// finds one token of each peer. The first batch is peer 0's answer and
/// peer 1's fragment; peer 0's own fragment found no token behind the
/// answer and is owed the next. At the second poll the answer stands aside
/// and the fragments of peers 2 and 3 fill the batch, so the request round
/// ends ahead of peer 0's. The answer stands aside once, so it takes the
/// token of the third poll, and the two polls repeat until the other
/// peers have sent their four fragments. Then the owed fragment is reached
/// and leaves on the turn. A core whose turn stood until the frame left
/// would send peer 0's fragment at the third poll in the place of its
/// answer.
#[test]
fn a_batch_that_other_peers_fill_leaves_the_owed_frame_no_token_and_the_answers_theirs() {
    let mut core = paced_among(4);
    for peer in 0..4 {
        let id = admitted_for(&mut core, peer);
        deliver(&mut core, id, 4, 0..4, 0);
    }
    let polls = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9].map(|poll| {
        let _ = answer_of(&mut core, 0);
        sent_among(&mut core, poll * 1_000, 2)
    });
    let answered = vec![(0, Kind::Parked), (1, Kind::Data)];
    let aside = vec![(2, Kind::Data), (3, Kind::Data)];
    let filled = [answered, aside].into_iter().cycle().take(8);
    let expected: Vec<_> = filled
        .chain([vec![(0, Kind::Parked)], vec![(0, Kind::Data)]])
        .collect();
    assert_eq!(
        polls.as_slice(),
        expected,
        "each poll's frames by peer: in eight polls whose batches the other peers' fragments fill, peer 0's answers take every second token and its owed fragment none; it leaves once their transfers have ended"
    );
}

#[test]
fn a_send_that_takes_a_refusal_alone_hands_the_next_poll_to_a_request_frame_it_left_beside_no_answer()
 {
    let refuse = |core: &mut Core<Chunk>, peer: u16| {
        let from = Admitted {
            peer: PeerId(peer),
            ..session(4)
        };
        let refused = core.get(from, &get(2, 0, 5), 0);
        assert_eq!(refused, GetOutcome::Refused(Status::InvalidRequest));
    };
    let offer = |core: &mut Core<Chunk>, take: usize| {
        let mut offered = Vec::new();
        core.poll(0, 64, |frames| {
            offered.extend(frames.map(|out| (out.peer.0, out.header.kind)));
            take
        });
        offered
    };
    let refusal = |peer| (peer, Kind::Error);
    let (first, answer, second) = (refusal(0), (1, Kind::Parked), refusal(1));
    let fragments = [(2, Kind::Data); 4];
    for (beside, ready, next) in [
        (None, true, [&fragments[..], &[first]]),
        (Some(answer), true, [&[answer, first], &fragments]),
        (Some(second), false, [&[second, first], &fragments]),
    ] {
        let mut core = paced_with(3, 8);
        let id = admitted_for(&mut core, 2);
        refuse(&mut core, 0);
        match beside {
            Some((peer, Kind::Parked)) => assert_eq!(answer_of(&mut core, peer), Answer::Queued),
            Some((peer, _)) => refuse(&mut core, peer),
            None => {}
        }
        if ready {
            deliver(&mut core, id, 4, 0..4, 0);
        }
        let staged = [first].into_iter().chain(beside);
        let staged: Vec<_> = staged
            .chain(fragments.into_iter().filter(|_| ready))
            .collect();
        assert_eq!(offer(&mut core, 1), staged, "premise: {beside:?}");
        refuse(&mut core, 0);
        if !ready {
            deliver(&mut core, id, 4, 0..4, 0);
        }
        assert_eq!(offer(&mut core, 0), next.concat(), "left beside {beside:?}");
    }
}
