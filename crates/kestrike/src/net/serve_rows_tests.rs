//! A core holds one checksum row and one digest row for each backing buffer a request may hold: `BUFFERS_PER_READ` plus the read commands its volume reads ahead.

use crate::net::datagram::{FRAME_OVERHEAD, HEADER_LEN, PeerId};
use crate::net::frame::{DATA_DIGEST_LEN, Header, Kind, Status};
use crate::net::geometry::{BUFFERS_PER_READ, FRAGMENT_LEN};
use crate::net::owner_tests::{OWNER, TestOwner};
use crate::net::pace::{Pacer, Shaper};
use crate::net::parked::{PLANT, Plant};
use crate::net::requests::{RequestId, RequestTable};
use crate::net::serve_tests::{CONFIG, Core, get, payload, session};
use crate::net::served::{Request, Requests};
use crate::net::session::Admitted;
use crate::storage::owner_fixture::{Device, arena, storage_reading_ahead_by};
use crate::storage::{EngineBudget, EngineBudgetExceeded, MAX_READ_AHEAD};

use super::{
    Answer, GetOutcome, Manifest, Out, ReplyBound, ServeConfig, ServeCore, Terminal, WireRequest,
};

type Chunk = Box<[u8]>;

const SLOTS: u32 = 4;
const WINDOWS: usize = 4;
const BATCH: u32 = 128;

/// Each row holds one checksum per window and a 64-bit validity mask. When `windows < 64`, the mask covers all `windows + 1` fragments a chunk can touch, so the row also holds one digest and one body checksum per fragment. Each row holds one count byte for its body checksums.
fn row_bytes(windows: usize) -> usize {
    let fragments = if windows < 64 { windows + 1 } else { 0 };
    let fragment = DATA_DIGEST_LEN + size_of::<u32>();
    windows * size_of::<u32>() + fragments * fragment + size_of::<u64>() + size_of::<u8>()
}

/// A request at depth `ahead` holds at most `BUFFERS_PER_READ + ahead` buffers, and each takes one row.
fn rows(ahead: u8) -> usize {
    BUFFERS_PER_READ as usize + usize::from(ahead)
}

fn built(ahead: u8) -> (Core<Chunk>, usize) {
    let table = RequestTable::<Request<Chunk>>::new(SLOTS, 2, 2);
    let mut budget = EngineBudget::new(1 << 20);
    let requests = Requests::new(table, CONFIG.slots, &mut budget).unwrap();
    let before = budget.used();
    let serve = ServeCore::new(
        CONFIG,
        &requests,
        BATCH,
        0,
        (WINDOWS as u32, ahead, SLOTS, (u32::MAX, 0)),
        &mut budget,
    )
    .unwrap();
    let charged = budget.used() - before;
    (Core { serve, requests }, charged)
}

#[test]
fn a_core_holds_and_charges_a_row_for_each_buffer_its_depth_allows() {
    let (_, shallow) = built(0);
    for ahead in 0..=MAX_READ_AHEAD {
        let (core, charged) = built(ahead);
        let held = SLOTS as usize * rows(ahead);
        assert_eq!(
            (
                core.serve.window_crcs.len(),
                core.serve.digests.len(),
                core.serve.digest_valid.len(),
                core.serve.body_crcs.len(),
                core.serve.body_crcs_held.len(),
            ),
            (
                held * WINDOWS,
                held * (WINDOWS + 1),
                held,
                held * (WINDOWS + 1),
                held
            ),
            "{ahead} ahead: checksum entries, digest entries, validity words, body checksums and their counts"
        );
        assert_eq!(
            Some(charged),
            ServeCore::charge(&CONFIG, 2, SLOTS, BATCH, WINDOWS as u32, ahead),
            "{ahead} ahead: construction charges the named bytes"
        );
        assert_eq!(
            charged - shallow,
            SLOTS as usize * usize::from(ahead) * row_bytes(WINDOWS),
            "{ahead} ahead: one row for each slot and command ahead"
        );
    }
}

fn filled(core: &mut Core<Chunk>, slot: u16, mark: u32) -> RequestId {
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: 16 * FRAGMENT_LEN,
    };
    let GetOutcome::Read { id, .. } = core.get(session(64), &get(slot, 1, 64), 0) else {
        panic!("premise: the GET starts a read");
    };
    core.read_started(id);
    let (mut outstanding, mut next) = (1, 0);
    loop {
        while core.wants_grant(id) {
            core.granted(id);
            outstanding += 1;
        }
        if outstanding == 0 {
            return id;
        }
        let start = u64::from(next) * u64::from(FRAGMENT_LEN);
        let bytes: Chunk = payload(FRAGMENT_LEN as usize).into();
        assert!(
            core.chunk(
                id,
                manifest,
                start..start + u64::from(FRAGMENT_LEN),
                bytes,
                &[mark + next],
                0
            ),
            "premise: the core takes chunk {next}"
        );
        outstanding -= 1;
        next += 1;
    }
}

#[test]
fn a_request_that_fills_its_buffers_keeps_each_chunk_in_a_row_of_its_own() {
    for ahead in [0, 3, MAX_READ_AHEAD] {
        let (mut core, _) = built(ahead);
        let marks = [0xA5A5_0000u32, 0x5A5A_0000];
        let ids = [
            filled(&mut core, 0, marks[0]),
            filled(&mut core, 1, marks[1]),
        ];
        assert_ne!(
            ids[0].slot(),
            ids[1].slot(),
            "premise: the requests hold different table slots"
        );
        let block = rows(ahead) * WINDOWS;
        for (id, mark) in ids.into_iter().zip(marks) {
            assert_eq!(
                core.retained(id),
                rows(ahead),
                "{ahead} ahead: the request holds every buffer its depth allows"
            );
            let table = &core.serve.window_crcs[usize::from(id.slot()) * block..][..block];
            let mut firsts: Vec<u32> = table.chunks(WINDOWS).map(|row| row[0]).collect();
            firsts.sort_unstable();
            let chunks: Vec<u32> = (0..rows(ahead) as u32).map(|n| mark + n).collect();
            assert_eq!(
                firsts, chunks,
                "{ahead} ahead: each chunk's checksum in a row of the request"
            );
        }
    }
}

fn owner_serve_charge(ahead: u8) -> (usize, usize, usize) {
    let storage = storage_reading_ahead_by(8, ahead);
    let buffers = arena(OWNER.request_slots * (BUFFERS_PER_READ + u32::from(ahead)));
    let Device { volume, .. } = Device::new(&storage, &buffers);
    let shape = volume.read_shape();
    assert_eq!(
        shape.read_ahead, ahead,
        "premise: the volume reads {ahead} ahead"
    );
    let charges = TestOwner::charges(&OWNER, &volume, 1).expect("the charges fit a usize");
    (
        charges.serve,
        OWNER.request_slots as usize,
        shape.read_windows as usize,
    )
}

#[test]
fn an_owners_serve_charge_adds_a_row_per_slot_for_each_command_its_volume_reads_ahead() {
    let (shallow, slots, windows) = owner_serve_charge(0);
    for ahead in [1, MAX_READ_AHEAD] {
        let (charge, same_slots, same_windows) = owner_serve_charge(ahead);
        assert_eq!(
            (same_slots, same_windows),
            (slots, windows),
            "premise: the volumes differ in read-ahead alone"
        );
        assert_eq!(
            charge.checked_sub(shallow),
            Some(slots * usize::from(ahead) * row_bytes(windows)),
            "{ahead} ahead over {slots} slots and {windows} windows"
        );
    }
}

/// A core of two peers whose rings hold `replies` entries each, under a pacer of `burst` tokens a peer that frees one in each millisecond.
fn ringed(replies: u32, burst: u64) -> Core<Chunk> {
    let config = ServeConfig {
        replies,
        rate_per_sec: 1_000,
        burst,
        ..CONFIG
    };
    let table = RequestTable::<Request<Chunk>>::new(SLOTS, 2, 2);
    let mut budget = EngineBudget::new(1 << 20);
    Core::new(config, table, 2, BATCH, 0, WINDOWS as u32, &mut budget)
        .expect("the core fits its budget")
}

/// The answers that stand queued in each peer's ring, read entry by entry from the ring's head with the index taken modulo the ring's width: the session, the wire request and the key of each.
fn live_answers(core: &Core<Chunk>) -> Vec<Vec<(u64, u64, [u8; 32])>> {
    let width = core.serve.config.replies as usize;
    (core.serve.reply_heads.iter().enumerate())
        .map(|(peer, &(head, len))| {
            (head as usize..head as usize + len as usize)
                .filter_map(|at| core.serve.replies[peer * width + at % width])
                .filter(|reply| matches!(reply.terminal, Terminal::Parked | Terminal::Reading))
                .map(|reply| (reply.epoch, reply.request, reply.key))
                .collect()
        })
        .collect()
}

/// One poll at `now_us` under a batch of 64 frames, each of which the send takes: the kind, the session, the wire request and the key of each frame. The poll returns the count of frames its send took. Behind the poll no ring queues two live answers for one session, wire request and key.
fn polled(core: &mut Core<Chunk>, now_us: u64) -> Vec<(Kind, u64, u64, [u8; 32])> {
    let mut sent = Vec::new();
    let taken = core.poll(now_us, 64, |frames| {
        frames
            .map(|out| {
                let header = out.header;
                sent.push((header.kind, out.epoch, header.request, header.key));
            })
            .count()
    });
    assert_eq!(
        taken,
        sent.len(),
        "the poll at {now_us} returns the count of frames that its send took"
    );
    for (peer, answers) in live_answers(core).iter().enumerate() {
        for (at, answer) in answers.iter().enumerate() {
            assert!(
                !answers[..at].contains(answer),
                "behind the poll at {now_us} the ring of peer {peer} queues two live answers for one request: {answers:?}"
            );
        }
    }
    sent
}

/// The reply rings' two bounds on the charge's arithmetic alone, with no ring allocated. The last total within the count's bound, `u32::MAX`, is 65,535 rings of 65,537 entries, and the first past it, `2^32`, is two rings of `2^31`, each the last width within the ring's bound.
#[test]
fn a_charge_admits_the_last_reply_geometry_within_each_bound_and_refuses_the_first_past_it() {
    let rows = [
        (ReplyBound::Ring, (1 << 31, 1), ((1 << 31) + 1, 1)),
        (ReplyBound::Count, (65_537, 65_535), (1 << 31, 2)),
    ];
    let charge = |(replies, peers): (u32, u16)| {
        let config = ServeConfig { replies, ..CONFIG };
        (
            ServeCore::reply_entries(replies, peers),
            ServeCore::charge(&config, peers, SLOTS, BATCH, WINDOWS as u32, 0).is_some(),
        )
    };
    let mut wrong = Vec::new();
    for (bound, within, past) in rows {
        let entries = within.0 as usize * usize::from(within.1);
        if charge(within) != (Ok(entries), true) {
            wrong.push(format!("the last geometry within {bound:?} does not start"));
        }
        if charge(past) != (Err(bound), false) {
            let found = charge(past);
            wrong.push(format!(
                "the first geometry past {bound:?} is not refused by it: {found:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A geometry the charge refuses is refused by the constructor under any budget, one of `usize::MAX` included, which would take a charge of that size: the budget stays unchanged and no ring is allocated. The table holds no peer, so a constructor that left the refusal to the budget would build a core of no ring entries and the case would read it built. A depth past the volume's maximum beside such a geometry reads the same refusal: the constructor judges the geometry ahead of the depth, which it asserts for a geometry it charges. Beside the refused width stands the last one within the ring's bound, `2^31`: over the same table of no peer the constructor builds a core of no ring entry and charges the bytes its charge names, so a constructor that refused one width too early fails here.
#[test]
fn a_core_refuses_a_reply_geometry_past_its_bounds_under_an_unlimited_budget() {
    let table = RequestTable::<Request<Chunk>>::new(SLOTS, 0, 2);
    let requests = Requests::new(table, CONFIG.slots, &mut EngineBudget::new(1 << 20)).unwrap();
    let accepted = ServeConfig {
        replies: 1 << 31,
        ..CONFIG
    };
    let mut charged = EngineBudget::unlimited();
    let reads = (WINDOWS as u32, 0, SLOTS, (u32::MAX, 0));
    let built = ServeCore::new(accepted, &requests, BATCH, 0, reads, &mut charged);
    assert_eq!(
        (
            built.as_ref().map(|core| core.replies.len()).ok(),
            Some(charged.used())
        ),
        (
            Some(0),
            ServeCore::charge(&accepted, 0, SLOTS, BATCH, WINDOWS as u32, 0)
        ),
        "the ring entries of a core built at the last width within the ring's bound, over a table of no peer, and the bytes its construction charged"
    );
    let mut budget = EngineBudget::unlimited();
    let config = ServeConfig {
        replies: (1 << 31) + 1,
        ..CONFIG
    };
    for read_ahead in [0, MAX_READ_AHEAD + 1] {
        let refused = ServeCore::new(
            config,
            &requests,
            BATCH,
            0,
            (WINDOWS as u32, read_ahead, SLOTS, (u32::MAX, 0)),
            &mut budget,
        )
        .err();
        assert_eq!(
            (refused, budget.used()),
            (
                Some(EngineBudgetExceeded {
                    limit: usize::MAX,
                    used: 0,
                    requested: usize::MAX,
                }),
                0
            ),
            "the constructor's refusal and the bytes it charged at a depth of {read_ahead}"
        );
    }
}

/// A PARKED answer queued under one session answers no GET frame of another: the same request and key under a later session queue an answer of their own, and that session's next frame shares it, behind the earlier session's answer in the ring. A CANCEL empties the queued answer of its own session alone. Behind the later session's CANCEL the earlier session's next frame still shares its answer and the later session's queues a new one; behind the earlier session's CANCEL, which ends the request, that session's next frame queues a new one and the later session's shares its own.
#[test]
fn a_queued_answer_of_another_session_answers_no_frame() {
    let (mut core, _) = built(0);
    let request = get(0, 7, 1);
    let later = Admitted {
        epoch: 5,
        ..session(1)
    };
    assert!(
        matches!(core.get(session(1), &request, 0), GetOutcome::Read { .. }),
        "premise: the request is live under the earlier session, so a CANCEL of its identity reaches the peer's queued replies"
    );
    let queue = |core: &mut Core<Chunk>, epoch| {
        (core.serve).queue_parked(
            crate::net::datagram::PeerId(0),
            WireRequest {
                epoch,
                request: request.request,
            },
            request.key,
        )
    };
    assert_eq!(
        [
            queue(&mut core, 4),
            queue(&mut core, 4),
            queue(&mut core, 5),
            queue(&mut core, 5)
        ],
        [
            Answer::Queued,
            Answer::Shared,
            Answer::Queued,
            Answer::Shared
        ],
        "a session's first frame queues its answer, its next shares it, another session's frame queues its own, and that session's next shares that one behind the first session's"
    );
    let cancel = Header {
        kind: Kind::Cancel,
        status: Status::Cancelled as u16,
        metadata_len: 0,
        body_len: 0,
        grant: 0,
        remaining_ms: 0,
        ..request
    };
    core.cancel(
        later,
        &Header {
            epoch: later.epoch,
            ..cancel
        },
        0,
    );
    assert_eq!(
        [queue(&mut core, 4), queue(&mut core, 5)],
        [Answer::Shared, Answer::Queued],
        "the later session's CANCEL leaves the earlier session's answer queued and empties its own"
    );
    core.cancel(session(1), &cancel, 0);
    assert_eq!(
        [queue(&mut core, 4), queue(&mut core, 5)],
        [Answer::Queued, Answer::Shared],
        "the earlier session's CANCEL empties its own answer and leaves the later session's queued"
    );
}

/// A queued PARKED answer answers the frames of its own wire request and key alone. Under one session, a frame of another wire request and a frame of the same wire request under another key each queue an answer of their own, and a second frame of each of the three then shares its own.
#[test]
fn a_queued_answer_of_another_request_or_key_answers_no_frame() {
    let (mut core, _) = built(0);
    let mut queue = |request, key| {
        let asked = WireRequest { epoch: 4, request };
        (core.serve).queue_parked(crate::net::datagram::PeerId(0), asked, [key; 32])
    };
    assert_eq!(
        [queue(7, 1), queue(8, 1), queue(7, 2)],
        [Answer::Queued; 3],
        "a request's first frame, another request's and the same request's under another key each queue an answer"
    );
    assert_eq!(
        [queue(7, 1), queue(8, 1), queue(7, 2)],
        [Answer::Shared; 3],
        "a second frame of each shares the answer queued for it"
    );
}

/// The lookup of a request's queued answer follows the ring where its queue wraps, at a ring of three entries and at one of eight: an index that a mask folded back would agree with the ring at eight entries and leave it at three. Peer 0's ring sends one answer fewer than its width, so its queue starts at the last entry; two further answers then stand in the last entry and the first. A second frame of each request shares its answer, the wrapped one included, and the ring queues two entries.
#[test]
fn a_queued_answer_is_found_where_the_rings_queue_wraps() {
    for replies in [3, 8] {
        let mut core = ringed(replies, replies.into());
        let queue = |core: &mut Core<Chunk>, request| {
            (core.serve).queue_parked(PeerId(0), WireRequest { epoch: 4, request }, [1; 32])
        };
        let width = u64::from(replies);
        for request in 1..width {
            assert_eq!(queue(&mut core, request), Answer::Queued);
        }
        let sent = polled(&mut core, 0).len();
        assert_eq!(
            (sent as u64, core.serve.reply_heads[0]),
            (width - 1, (replies - 1, 0)),
            "premise: the ring of {replies} entries sent all but one of that many answers, and its empty queue starts at its last entry"
        );
        assert_eq!(
            [width, width + 1, width, width + 1].map(|request| queue(&mut core, request)),
            [
                Answer::Queued,
                Answer::Queued,
                Answer::Shared,
                Answer::Shared
            ],
            "in a ring of {replies} entries the answer in the last entry and the one that wrapped to the first each answer their request's next frame"
        );
        assert_eq!(
            core.serve.reply_heads[0],
            (replies - 1, 2),
            "the ring of {replies} entries queues the two answers"
        );
    }
}

/// A request's wake and its end empty the answer that the ring queues for that request under its own session, at the entry the lookup found, and leave the answer that stands ahead of it. The request of wire slot 0 is live under session epoch 5, and an earlier answer is queued ahead of its own: in the first row another request's, under the same session, and in the other two an earlier session's, epoch 4, for the same wire request and key. The first and the third row end the request and the second wakes it. Behind each the earlier answer leaves and no PARKED frame of the request does, beside the ended request's ERROR, in whichever order the poll stages the two. A cleanup at the ring's oldest entry would empty the earlier answer and send the request's own, and a lookup that looked for the session in the first entry of the wire request and key alone would empty none under two sessions and send both.
#[test]
fn a_wake_and_an_end_empty_their_requests_answer_behind_an_earlier_one() {
    let rows = [
        ("an end behind another request's answer", (5, 1), false),
        ("a wake behind an earlier session's answer", (4, 0), true),
        ("an end behind an earlier session's answer", (4, 0), false),
    ];
    for (row, (epoch, slot), wakes) in rows {
        let (mut core, _) = built(0);
        let later = Admitted {
            epoch: 5,
            ..session(1)
        };
        let request = Header {
            epoch: later.epoch,
            ..get(0, 7, 1)
        };
        let GetOutcome::Read { id, .. } = core.get(later, &request, 0) else {
            panic!("premise: the GET starts a read under the later session");
        };
        let earlier = (epoch, get(slot, 7, 1).request);
        let key = request.key;
        let queued = [earlier, (5, request.request)].map(|(epoch, request)| {
            (core.serve).queue_parked(PeerId(0), WireRequest { epoch, request }, key)
        });
        assert_eq!(
            queued,
            [Answer::Queued; 2],
            "premise of {row}: the earlier answer stands queued ahead of the request's own"
        );
        if wakes {
            core.serve.woke(&mut core.requests, id, 0);
        } else {
            core.read_refused(id, Status::OwnerUnavailable, 0);
        }
        let (answers, others): (Vec<_>, Vec<_>) =
            (polled(&mut core, 0).into_iter()).partition(|(kind, ..)| *kind == Kind::Parked);
        let ended = if wakes {
            vec![]
        } else {
            vec![(Kind::Error, 5, request.request, key)]
        };
        assert_eq!(
            (answers, others),
            (vec![(Kind::Parked, earlier.0, earlier.1, key)], ended),
            "{row}: the PARKED frames that leave, by session, wire request and key, and the other frames"
        );
    }
}

/// A ring's history under the check that [`polled`] runs behind each poll. Two requests of one session stand live, and the ring of three entries drains one frame in each millisecond while a poll runs each half of one. Up to the fifth poll each poll's receive step brings two frames of the first request and one of the second; the first request then wakes, and up to the ninth poll each step brings two frames of the second, which then ends with an ERROR. Each frame queues an answer or shares one, six and seventeen of the twenty-three by the schedule, and none drops: the ring never queues more than the two requests' answers; no PARKED frame names the first request from the poll of its wake on or the second from the poll of its end on, since the wake and the end each run ahead of that poll's send, with an answer of the request queued and a token of the pacer free; and the second's ERROR leaves once. The history keeps of each frame its session's epoch and its key beside its poll, its kind and its wire request: each frame names one of the two requests under the session's epoch and the key that the answers were queued under, the ERROR among them. Behind at least one poll the ring queued two live answers, of the two requests, so the check compared entries.
#[test]
fn a_ring_queues_one_live_answer_for_a_request_behind_every_poll() {
    let mut core = ringed(3, 1);
    let requests = [get(0, 7, 1), get(1, 9, 1)];
    let ids = requests.map(|request| {
        let GetOutcome::Read { id, .. } = core.get(session(1), &request, 0) else {
            panic!("premise: the GET starts a read");
        };
        id
    });
    let wires = requests.map(|request| request.request);
    let (wake, end) = (4, 8);
    let mut counted = [0u32; 3];
    let mut sent = Vec::new();
    let mut most = 0;
    for poll in 0..12u64 {
        let now = poll * 500;
        let frames: &[u64] = match poll {
            poll if poll <= wake => &[wires[0], wires[0], wires[1]],
            poll if poll <= end => &[wires[1], wires[1]],
            _ => &[],
        };
        for &request in frames {
            let asked = WireRequest { epoch: 4, request };
            let answer = core.serve.queue_parked(PeerId(0), asked, requests[0].key);
            counted[match answer {
                Answer::Queued => 0,
                Answer::Shared => 1,
                Answer::Dropped => 2,
            }] += 1;
        }
        if poll == wake {
            core.serve.woke(&mut core.requests, ids[0], now);
        }
        if poll == end {
            core.read_refused(ids[1], Status::OwnerUnavailable, now);
        }
        let frames = polled(&mut core, now);
        most = most.max(live_answers(&core)[0].len());
        sent.extend(
            frames
                .into_iter()
                .map(|(kind, epoch, request, key)| (poll, kind, epoch, request, key)),
        );
    }
    assert!(
        most >= 2,
        "premise: behind a poll the ring queued two live answers, so the check compared entries: {most} at the most"
    );
    // By the schedule: the first request's frames queue an answer in the polls 0 and 1, the second behind the token that the poll 0 gave the first, and share one else; the second's queue one in the polls 0, 3, 5 and 7, each but the first behind the poll that sent its last, and share one else.
    assert_eq!(
        counted,
        [6, 17, 0],
        "the answers that the history's 23 frames queued, shared and dropped"
    );
    let key = requests[0].key;
    let stale = |&&(poll, kind, _, request, _): &&(u64, Kind, u64, u64, [u8; 32])| {
        kind == Kind::Parked
            && ((request == wires[0] && poll >= wake) || (request == wires[1] && poll >= end))
    };
    let errors: Vec<_> = (sent.iter())
        .filter(|(_, kind, ..)| *kind != Kind::Parked)
        .map(|&(_, kind, epoch, request, key)| (kind, epoch, request, key))
        .collect();
    assert!(
        sent.iter().filter(stale).count() == 0 && errors == [(Kind::Error, 4, wires[1], key)],
        "no PARKED frame names a request from the poll of its wake or of its end on, and the ended request's ERROR leaves once, under its session and its key: {sent:?}"
    );
    let named = |&(_, _, epoch, request, held): &(u64, Kind, u64, u64, [u8; 32])| {
        epoch == 4 && wires.contains(&request) && held == key
    };
    assert!(
        sent.iter().all(named),
        "each frame of the history names one of the two requests under the session's epoch, 4, and the key its answers were queued under: {sent:?}"
    );
}

/// The planted core queues an answer for each frame, so a request's second answer stands queued beside its first behind the second poll, and the check that each poll runs fails.
#[test]
#[should_panic(
    expected = "behind the poll at 500 the ring of peer 0 queues two live answers for one request"
)]
fn negative_control_a_core_that_queues_an_answer_for_each_frame_fails_the_check_behind_a_poll() {
    PLANT.with(|plant| plant.set(Plant::AnswerEach));
    a_ring_queues_one_live_answer_for_a_request_behind_every_poll();
}

/// A body's run spends what its frames would one by one: a token of its peer and, of the egress, its bytes for each frame that leaves, none for one that a prefix leaves out, and it stops at the frame whose token or bytes are not there. Fresh buckets charged frame by frame give the count the run stages, and that count is held to the row's own figures: the lesser of the peer's tokens and, for a shaped core, of the fragments whose bytes a full bucket holds. Each frame the run offers its send is held to the body, in the poll that stages the run and in the later poll that offers again what the send left: it goes to the peer of the GET, it is the DATA fragment of its ordinal in the body, at that fragment's offset, of that fragment's length and with that fragment's bytes. The body marks each fragment with its ordinal, the short last one too, so no two fragments hold the same bytes. A handoff that gave a staged fragment another fragment's frame, the one ahead of a short last fragment in that fragment's place among them, fails at the frame's index or its length; one that kept a frame's header and length and took its bytes from another place of the body, the start of the one retained chunk among them, fails at the frame's bytes; and one that counted an offset from the start of its batch fails at the frames offered again. The buckets behind the send are stated from the frames that left and by no refund: the pacer of the GET's peer holds its burst less a token for each of them, the other peer's pacer holds its whole burst, and the shaper stands as the one the core began with behind one charge of the bytes that those frames handed over, the link's and the header's with each payload's as the send read it. Each row runs once for each of the core's two peers, so a refund that went to the first peer's pacer whichever peer the frame was for fails the second peer's rows whose send left a staged frame. A refund that gave back nothing, or fewer bytes than its frame's, fails each row whose send left a staged frame. A refund of more than its frame's fails the rows whose send also took a frame: where none left, the full bucket and the interval's count at zero hide the excess. The rows run over four bodies. The first two end in a fragment 100 bytes short. A full bucket holds fifteen of the twenty fragments of the first, so its shaped rows refund full frames alone; it holds all fourteen of the second with room left, so those of its shaped rows that have a token for each fragment stage the short one, and those among them whose send takes fewer leave it to the refund. The sixteen frames of the third sum to the bucket's size to the byte, fifteen of 8,426 bytes and one of 4,682, so a shaped row with a token for each stages the last frame on a bucket that holds its bytes and none more: a shaper that asked for a byte beyond a frame's own leaves that frame for a refill and fails the row. The fourth body is one byte longer, so its last frame asks 4,683 bytes of a bucket that holds 4,682 behind the fifteen: no shaped row stages it, and a shaper that let a frame overdraw the bucket by a byte fails the row at the count of fifteen, which the frames' sizes give and no shaper.
#[test]
fn a_run_charges_the_pacer_and_the_shaper_for_the_frames_that_leave_and_stops_at_the_refused_one() {
    assert_eq!(
        (
            charged_rows(20 * FRAGMENT_LEN - 100),
            charged_rows(14 * FRAGMENT_LEN - 100) > 0
        ),
        (0, true),
        "premise: no shaped row of twenty fragments stages the short last one, and a shaped row of fourteen stages it and its send leaves it"
    );
    let exact = Shaper::BURST as u32 - 16 * (FRAME_OVERHEAD + HEADER_LEN) as u32;
    assert_eq!(
        (
            exact,
            exact.div_ceil(FRAGMENT_LEN),
            15 * 8_426 + 4_682,
            Shaper::BURST
        ),
        (15 * FRAGMENT_LEN + 4_448, 16, 131_072, 131_072),
        "premise: the third body is fifteen whole fragments and one of 4,448 bytes, and its sixteen frames, 234 bytes of link and frame header on each, sum to the bucket's size"
    );
    assert!(
        charged_rows(exact) > 0,
        "a shaped row whose sixteen frames use the bucket to the byte stages the last of them"
    );
    assert_eq!(
        charged_rows(exact + 1),
        0,
        "no shaped row stages a sixteenth frame that asks one byte more than the bucket holds behind fifteen"
    );
}

/// The rows of the case above over a body of `body` bytes, whose last fragment is a short one, each row for each of the core's two peers. Returns how many shaped rows staged that last fragment and left it to the refund.
fn charged_rows(body: u32) -> usize {
    let now = Shaper::CONTROL_US;
    let count = body.div_ceil(FRAGMENT_LEN);
    assert!(
        !body.is_multiple_of(FRAGMENT_LEN),
        "premise: the body's last fragment is a short one"
    );
    // The pattern repeats each 256 bytes, which alone would give every fragment the bytes of the first: each fragment's bytes are turned by its ordinal, the short last one's too.
    let mut stored = payload(body as usize);
    for (ordinal, fragment) in stored.chunks_mut(FRAGMENT_LEN as usize).enumerate() {
        for byte in fragment {
            *byte ^= ordinal as u8;
        }
    }
    assert!(
        (0..count as usize)
            .all(|ordinal| stored[ordinal * FRAGMENT_LEN as usize] == 3 ^ ordinal as u8),
        "premise: each fragment of the body opens with the pattern's first byte, 3, turned by its ordinal, so no two fragments open alike"
    );
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: body,
    };
    let mut short = 0;
    for (shaped, peer) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
        for tokens in 1..=u64::from(count) + 1 {
            for sent in [0, 1, 7, 8, 9, 13, usize::MAX] {
                let config = ServeConfig {
                    burst: tokens,
                    ..CONFIG
                };
                let table = RequestTable::<Request<Chunk>>::new(SLOTS, 2, 2);
                let mut budget = EngineBudget::new(1 << 20);
                let mut core = Core::new(config, table, 2, BATCH, now, 32, &mut budget).unwrap();
                let mut shaper = Shaper::new(now);
                if shaped {
                    // The count of a second step rises, which shapes the core at the floor under a full bucket.
                    for (step, exceeded) in [(now, 0), (now, 1)] {
                        core.control(step, Some(exceeded));
                        shaper.control(step, Some(exceeded));
                    }
                }
                let mut pacer = Pacer::new(config.rate_per_sec, tokens, now);
                let unspent = shaper;
                let reader = Admitted {
                    peer: PeerId(peer),
                    ..session(64)
                };
                let GetOutcome::Read { id, .. } = core.get(reader, &get(1, 1, 64), now) else {
                    panic!("premise: the GET starts a read");
                };
                core.read_started(id);
                let bytes: Chunk = stored.clone().into();
                assert!(core.chunk(id, manifest, 0..u64::from(body), bytes, &[], now));
                let wire = |index: u32| {
                    let len = (body - index * FRAGMENT_LEN).min(FRAGMENT_LEN);
                    (FRAME_OVERHEAD + HEADER_LEN) as u64 + u64::from(len)
                };
                let case = format!(
                    "{count} fragments, shaped {shaped}, peer {peer}, {tokens} tokens, {sent} sent"
                );
                // The bytes each offered frame hands over, in the order the send reads them: the link's and the header's with the payload's.
                let mut offered = Vec::new();
                let taken = core.poll(now, BATCH as usize, |frames| {
                    for frame in frames {
                        let place = offered.len() as u32;
                        offered.push(handed_over(&frame, reader.peer, place, &stored, &case));
                    }
                    offered.len().min(sent)
                });
                let staged = offered.len();
                let admitted = (0..count).take_while(|index| {
                    let admitted = pacer.ready(now) && shaper.take(now, wire(*index));
                    if admitted {
                        pacer.spend();
                    }
                    admitted
                });
                let admitted = admitted.count();
                assert_eq!((staged, taken), (admitted, admitted.min(sent)), "{case}");
                // The fragments whose bytes one full bucket holds, summed from their sizes; the byte limit binds a shaped core alone.
                let held = (1..=count)
                    .take_while(|frames| (0..*frames).map(wire).sum::<u64>() <= Shaper::BURST)
                    .count();
                let fits = if shaped { held } else { count as usize };
                assert_eq!(
                    admitted,
                    fits.min(tokens as usize),
                    "{case}: the count the buckets admit is the lesser of the byte limit's and the token limit's"
                );
                short += usize::from(shaped && staged == count as usize && taken < staged);
                let egress: u64 = offered[..taken].iter().sum();
                let full = tokens * 1_000_000;
                assert_eq!(
                    (
                        core.serve.pacers[usize::from(peer)].parts(),
                        core.serve.pacers[usize::from(1 - peer)].parts()
                    ),
                    (
                        (
                            config.rate_per_sec,
                            full,
                            (tokens - taken as u64) * 1_000_000,
                            now
                        ),
                        (config.rate_per_sec, full, full, now)
                    ),
                    "{case}: each pacer's rate, its burst and its tokens in millionths, and the time of its last refill, the GET's peer's first and then the other peer's, which stays full"
                );
                let mut charged = unspent;
                assert!(charged.take(now, egress), "{case}");
                assert_eq!(core.serve.shaper, charged, "{case}");
                core.check_indexes();
                // A bucket full again admits the rest from the first fragment that did not leave, and each frame it offers again is its fragment of the body.
                let later = now + Shaper::CONTROL_US;
                let mut again = taken as u32;
                core.poll(later, BATCH as usize, |frames| {
                    for frame in frames {
                        handed_over(&frame, reader.peer, again, &stored, &case);
                        again += 1;
                    }
                    0
                });
                assert_eq!(
                    again > taken as u32,
                    taken < count as usize,
                    "{case}: the later poll offers again from the first fragment that did not leave, where one is left"
                );
            }
        }
    }
    short
}

/// Holds `frame`, the offer of fragment `ordinal` of the body `stored` to `peer`, to that fragment: it goes to that peer, it is the DATA frame of that index, at that fragment's offset, its header and its payload pieces have that fragment's length, and the pieces carry that fragment's bytes. Returns the bytes the frame hands over: the link's and the header's with its payload's.
fn handed_over(frame: &Out<'_, '_>, peer: PeerId, ordinal: u32, stored: &[u8], case: &str) -> u64 {
    let start = (ordinal * FRAGMENT_LEN) as usize;
    let end = (start + FRAGMENT_LEN as usize).min(stored.len());
    let fragment = &stored[start..end];
    let carried: usize = frame.payload.iter().map(|piece| piece.len()).sum();
    assert_eq!(
        (
            frame.peer,
            frame.header.kind,
            frame.header.index,
            frame.header.offset,
            frame.header.datagram_len as usize,
            carried
        ),
        (
            peer,
            Kind::Data,
            ordinal,
            start as u64,
            fragment.len(),
            fragment.len()
        ),
        "{case}: the frame offered for fragment {ordinal} goes to the GET's peer and is the DATA frame of that fragment, at its offset, and its header and its payload have that fragment's length"
    );
    assert!(
        frame
            .payload
            .iter()
            .flat_map(|piece| piece.bytes())
            .eq(fragment),
        "{case}: the frame offered for fragment {ordinal} carries that fragment's bytes"
    );
    (FRAME_OVERHEAD + HEADER_LEN + carried) as u64
}
