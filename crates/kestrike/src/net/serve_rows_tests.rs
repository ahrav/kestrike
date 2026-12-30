//! A core holds one checksum row and one digest row for each backing buffer a request may hold: `BUFFERS_PER_READ` plus the read commands its volume reads ahead.

use crate::net::datagram::{FRAME_OVERHEAD, HEADER_LEN};
use crate::net::frame::{DATA_DIGEST_LEN, Header, Kind, Status};
use crate::net::geometry::{BUFFERS_PER_READ, FRAGMENT_LEN};
use crate::net::owner_tests::{OWNER, TestOwner};
use crate::net::pace::{Pacer, Shaper};
use crate::net::requests::{RequestId, RequestTable};
use crate::net::serve_tests::{CONFIG, Core, get, payload, session};
use crate::net::served::{Request, Requests};
use crate::net::session::Admitted;
use crate::storage::owner_fixture::{Device, arena, storage_reading_ahead_by};
use crate::storage::{EngineBudget, EngineBudgetExceeded, MAX_READ_AHEAD};

use super::{Answer, GetOutcome, Manifest, ReplyBound, ServeConfig, ServeCore, WireRequest};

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

/// A geometry the charge refuses is refused by the constructor under any budget, one of `usize::MAX` included, which would take a charge of that size: the budget stays unchanged and no ring is allocated. The table holds no peer, so a constructor that left the refusal to the budget would build a core of no ring entries and the case would read it built. A depth past the volume's maximum beside such a geometry reads the same refusal: the constructor judges the geometry ahead of the depth, which it asserts for a geometry it charges.
#[test]
fn a_core_refuses_a_reply_geometry_past_its_bounds_under_an_unlimited_budget() {
    let table = RequestTable::<Request<Chunk>>::new(SLOTS, 0, 2);
    let requests = Requests::new(table, CONFIG.slots, &mut EngineBudget::new(1 << 20)).unwrap();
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

/// A PARKED answer queued under one session answers no GET frame of another: the same request and key under a later session queue an answer of their own. A CANCEL empties the queued answer of its own session alone. Behind the later session's CANCEL the earlier session's next frame still shares its answer and the later session's queues a new one; behind the earlier session's CANCEL, which ends the request, that session's next frame queues a new one and the later session's shares its own.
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
            queue(&mut core, 5)
        ],
        [Answer::Queued, Answer::Shared, Answer::Queued],
        "a session's first frame queues its answer, its next shares it, and another session's frame queues its own"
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
    core.cancel(later, &cancel, 0);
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

/// The lookup of a request's queued answer follows the ring where its queue wraps. Peer 0's ring of eight entries sends seven answers, so its queue starts at the last entry; two further answers then stand in the last entry and the first. A second frame of each request shares its answer, the wrapped one included, and the ring queues two entries.
#[test]
fn a_queued_answer_is_found_where_the_rings_queue_wraps() {
    let (mut core, _) = built(0);
    let peer = crate::net::datagram::PeerId(0);
    let queue = |core: &mut Core<Chunk>, request| {
        (core.serve).queue_parked(peer, WireRequest { epoch: 4, request }, [1; 32])
    };
    let width = u64::from(CONFIG.replies);
    for request in 1..width {
        assert_eq!(queue(&mut core, request), Answer::Queued);
    }
    let sent = core.poll(0, 64, |frames| frames.count());
    assert_eq!(
        (sent as u64, core.serve.reply_heads[0]),
        (width - 1, (CONFIG.replies - 1, 0)),
        "premise: the ring sent seven answers, and its empty queue starts at its last entry"
    );
    assert_eq!(
        [width, width + 1, width, width + 1].map(|request| queue(&mut core, request)),
        [
            Answer::Queued,
            Answer::Queued,
            Answer::Shared,
            Answer::Shared
        ],
        "the answer in the ring's last entry and the one that wrapped to its first each answer their request's next frame"
    );
    assert_eq!(
        core.serve.reply_heads[0],
        (CONFIG.replies - 1, 2),
        "the ring queues the two answers"
    );
}

/// A body's run spends what its frames would one by one: a token of its peer and, of the egress, its bytes for each frame that leaves, none for one that a prefix leaves out, and it stops at the frame whose token or bytes are not there. The expected buckets are fresh ones charged frame by frame.
#[test]
fn a_run_charges_the_pacer_and_the_shaper_for_the_frames_that_leave_and_stops_at_the_refused_one() {
    const COUNT: u32 = 20;
    let now = Shaper::CONTROL_US;
    let body = COUNT * FRAGMENT_LEN - 100;
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: body,
    };
    for shaped in [false, true] {
        for tokens in 1..=u64::from(COUNT) + 1 {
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
                let GetOutcome::Read { id, .. } = core.get(session(64), &get(1, 1, 64), now) else {
                    panic!("premise: the GET starts a read");
                };
                core.read_started(id);
                let bytes: Chunk = payload(body as usize).into();
                assert!(core.chunk(id, manifest, 0..u64::from(body), bytes, &[], now));
                let wire = |index: u32| {
                    let len = (body - index * FRAGMENT_LEN).min(FRAGMENT_LEN);
                    (FRAME_OVERHEAD + HEADER_LEN) as u64 + u64::from(len)
                };
                let mut staged = 0;
                let taken = core.poll(now, BATCH as usize, |frames| {
                    staged = frames.count();
                    staged.min(sent)
                });
                let admitted = (0..COUNT).take_while(|index| {
                    let admitted = pacer.ready(now) && shaper.take(now, wire(*index));
                    if admitted {
                        pacer.spend();
                    }
                    admitted
                });
                let admitted = admitted.count();
                let case = format!("shaped {shaped}, {tokens} tokens, {sent} sent");
                assert_eq!((staged, taken), (admitted, admitted.min(sent)), "{case}");
                assert_eq!(
                    admitted < COUNT as usize,
                    shaped || tokens < u64::from(COUNT),
                    "{case}"
                );
                for index in taken..admitted {
                    pacer.refund();
                    shaper.refund(wire(index as u32));
                }
                assert_eq!(core.serve.pacers[0], pacer, "{case}");
                assert_eq!(core.serve.shaper, shaper, "{case}");
                core.check_indexes();
                // A bucket full again admits the rest from the first fragment that did not leave.
                let later = now + Shaper::CONTROL_US;
                let mut next = None;
                core.poll(later, BATCH as usize, |frames| {
                    next = frames.next().map(|frame| frame.header.index);
                    0
                });
                assert_eq!(
                    next,
                    (taken < COUNT as usize).then_some(taken as u32),
                    "{case}"
                );
            }
        }
    }
}
