use crate::storage::EngineBudget;

use super::frame::{Header, Kind};
use super::requests::{RequestId, RequestTable};
use super::serve::{Answer, GetOutcome, Manifest, ReadEnd, ServeConfig};
use super::serve_tests::{CONFIG, Core, ack, get, payload, session};
use super::served::Request;

type Chunk = Box<[u8]>;

const FRAGMENT: u64 = 8192;
const SPAN_US: u64 = 100_000;

fn core(replies: u32) -> Core<Chunk> {
    let config = ServeConfig {
        replies,
        max_wait_us: 10_000_000,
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

fn deliver(
    core: &mut Core<Chunk>,
    id: RequestId,
    of: u64,
    fragments: std::ops::Range<u64>,
    now_us: u64,
) {
    let range = fragments.start * FRAGMENT..fragments.end * FRAGMENT;
    let bytes = payload((range.end - range.start) as usize).into();
    assert!(core.chunk(id, manifest(of), range, bytes, &[], now_us));
}

fn sent(core: &mut Core<Chunk>, now_us: u64) -> Vec<(Kind, u32)> {
    let mut sent = Vec::new();
    core.poll(now_us, 64, |frames| {
        frames
            .map(|out| sent.push((out.header.kind, out.header.index)))
            .count()
    });
    sent
}

fn answer(core: &mut Core<Chunk>, id: RequestId, now_us: u64) -> Option<Answer> {
    core.serve.answer_read(&mut core.requests, id, now_us)
}

fn acked(
    core: &mut Core<Chunk>,
    request: &Header,
    of: u64,
    base: u32,
    grant: u32,
    now_us: u64,
) -> Option<RequestId> {
    let header = ack(request, &manifest(of), base, grant);
    core.serve
        .ack(&mut core.requests, session(4), &header, now_us)
}

#[test]
fn a_request_draws_an_answer_only_while_it_waits_on_its_read() {
    let mut drawn = Vec::new();
    let mut state =
        |name: &'static str, build: &dyn Fn(&mut Core<Chunk>, &Header) -> RequestId, grant: u32| {
            let mut core = core(8);
            let request = asked(grant);
            let id = build(&mut core, &request);
            drawn.push((name, answer(&mut core, id, SPAN_US)));
        };
    state(
        "the first command is out",
        &|core, request| admitted(core, request),
        4,
    );
    state(
        "START is unacknowledged",
        &|core, request| {
            let id = admitted(core, request);
            deliver(core, id, 4, 0..2, 0);
            sent(core, 0);
            id
        },
        4,
    );
    state(
        "the next fragment is at the device",
        &|core, request| {
            let id = admitted(core, request);
            deliver(core, id, 4, 0..2, 0);
            sent(core, 0);
            acked(core, request, 4, 2, 4, 0);
            id
        },
        4,
    );
    state(
        "the grant is spent",
        &|core, request| {
            let id = admitted(core, request);
            deliver(core, id, 4, 0..3, 0);
            sent(core, 0);
            acked(core, request, 4, 2, 2, 0);
            id
        },
        2,
    );
    state(
        "a granted fragment is retained and unsent",
        &|core, request| {
            let id = admitted(core, request);
            deliver(core, id, 4, 0..3, 0);
            sent(core, 0);
            acked(core, request, 4, 2, 4, 0);
            id
        },
        2,
    );
    state(
        "every fragment is acknowledged and the read's end is out",
        &|core, request| {
            let id = admitted(core, request);
            deliver(core, id, 2, 0..2, 0);
            sent(core, 0);
            acked(core, request, 2, 2, 4, 0);
            id
        },
        4,
    );
    state(
        "the read completed",
        &|core, request| {
            let id = admitted(core, request);
            deliver(core, id, 2, 0..2, 0);
            core.read_done(id, ReadEnd::Complete(manifest(2)), 0);
            sent(core, 0);
            acked(core, request, 2, 2, 4, 0);
            id
        },
        4,
    );
    state(
        "the request ended",
        &|core, request| {
            let id = admitted(core, request);
            let cancel = Header {
                kind: Kind::Cancel,
                ..*request
            };
            core.cancel(session(4), &cancel, 0);
            id
        },
        4,
    );
    assert_eq!(
        drawn,
        [
            ("the first command is out", Some(Answer::Queued)),
            ("START is unacknowledged", None),
            ("the next fragment is at the device", Some(Answer::Queued)),
            ("the grant is spent", None),
            ("a granted fragment is retained and unsent", None),
            (
                "every fragment is acknowledged and the read's end is out",
                Some(Answer::Queued)
            ),
            ("the read completed", None),
            ("the request ended", None),
        ]
    );
}

#[test]
fn a_requests_answers_are_a_span_behind_its_progress_and_its_last_answer() {
    let mut core = core(8);
    let request = asked(4);
    let id = admitted(&mut core, &request);
    deliver(&mut core, id, 4, 0..2, 0);
    sent(&mut core, 0);
    assert_eq!(acked(&mut core, &request, 4, 1, 4, 0), None);
    assert_eq!(acked(&mut core, &request, 4, 2, 4, 50_000), None);
    let mut drawn = Vec::new();
    for now_us in [
        50_000 + SPAN_US - 1,
        50_000 + SPAN_US,
        50_000 + 2 * SPAN_US - 1,
        50_000 + 2 * SPAN_US,
        9_999_999,
        10_000_000,
    ] {
        let repeated = acked(&mut core, &request, 4, 2, 4, now_us) == Some(id);
        let answer = answer(&mut core, id, now_us);
        let frames = sent(&mut core, now_us);
        drawn.push((now_us, repeated, answer, frames));
    }
    let parked = |queued: bool| {
        if queued {
            (Some(Answer::Queued), vec![(Kind::Parked, 0)])
        } else {
            (None, Vec::new())
        }
    };
    let expected: Vec<_> = [
        (149_999, false),
        (150_000, true),
        (249_999, false),
        (250_000, true),
        (9_999_999, true),
        (10_000_000, false),
    ]
    .into_iter()
    .map(|(now_us, queued)| (now_us, true, parked(queued).0, parked(queued).1))
    .collect();
    assert_eq!(
        drawn, expected,
        "progress at 50 ms and each queued answer start a span of 100 ms, and the deadline at 10 s ends the answers"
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
    let refusal = sent(&mut core, SPAN_US);
    let queued = answer(&mut core, id, SPAN_US + 100);
    let shared = answer(&mut core, id, 2 * SPAN_US + 100);
    let frames = sent(&mut core, 2 * SPAN_US + 100);
    let next = answer(&mut core, id, 2 * SPAN_US + 200);
    assert_eq!(
        (dropped, refusal, queued, shared, frames, next),
        (
            Some(Answer::Dropped),
            vec![(Kind::Error, 0)],
            Some(Answer::Queued),
            Some(Answer::Shared),
            vec![(Kind::Parked, 0)],
            Some(Answer::Queued),
        ),
        "a full ring of one entry drops the answer, the next frame queues one a turn later, and the queued answer answers a frame a span later"
    );
}

#[test]
fn the_reads_next_chunk_and_its_end_empty_the_queued_answer() {
    let mut frames = Vec::new();
    for ends in [false, true] {
        let mut core = core(8);
        let request = asked(4);
        let id = admitted(&mut core, &request);
        if ends {
            deliver(&mut core, id, 2, 0..2, 0);
            sent(&mut core, 0);
            acked(&mut core, &request, 2, 2, 4, 0);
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
            (
                Some(Answer::Queued),
                vec![(Kind::Start, 0), (Kind::Data, 0)]
            ),
            (Some(Answer::Queued), vec![(Kind::Complete, 2)]),
        ],
        "the frames a chunk and the read's end bring leave with no PARKED frame ahead of them"
    );
}

#[test]
fn an_ack_names_its_request_only_where_it_moves_neither_base_nor_grant() {
    let mut core = core(8);
    let request = asked(2);
    let id = admitted(&mut core, &request);
    deliver(&mut core, id, 4, 0..2, 0);
    sent(&mut core, 0);
    let named = [
        acked(&mut core, &request, 4, 0, 2, 0),
        acked(&mut core, &request, 4, 0, 2, 0),
        acked(&mut core, &request, 4, 1, 2, 0),
        acked(&mut core, &request, 4, 1, 3, 0),
        acked(&mut core, &request, 4, 1, 3, 0),
        acked(&mut core, &request, 4, 0, 3, 0),
    ];
    assert_eq!(
        named,
        [None, Some(id), None, None, Some(id), None],
        "the ACK of START, its repeat, a raised base, a raised grant, its repeat, and a stale ACK"
    );
}
