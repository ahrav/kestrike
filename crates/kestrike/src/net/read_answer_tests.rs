use crate::storage::EngineBudget;

use super::frame::{Header, Kind};
use super::get_retry_wait_tests::owner_poll as sent;
use super::requests::{RequestId, RequestTable};
use super::serve::{Answer, GetOutcome, Manifest, ReadEnd, ServeConfig};
use super::serve_tests::{CONFIG, Core, ack, get, payload, session};
use super::served::Request;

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

#[test]
fn a_hit_of_two_windows_whose_second_read_is_slow_draws_its_answer_inside_the_client_s_ladder() {
    const LADDER_US: u64 = 3_000 * (1 + 2 + 4 + 28 * 8);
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
    assert!(
        answer_us - first_send_us < LADDER_US,
        "the answer leaves 100.5 ms behind the first DATA frame's send, inside a client's ladder of 693 ms"
    );
}
