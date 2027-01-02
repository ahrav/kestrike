//! Packed GETs at the client over its test owner and a throttled transport: the GET frames one poll hands out leave
//! as one block in the fewest datagrams of up to eight frames, every other frame keeps a datagram of its own, a
//! transport that takes a prefix of the datagrams leaves exactly the frames of the rest due, a spent send sequence
//! drops the frames it did not stage, and the fetch report counts GETs per datagram and the time from admission to
//! each GET's first taken send. Assertions about what the client sent read literal lengths and parse each 192-byte
//! chunk as one frame.

use super::*;

use super::super::datagram::MAX_PACKED_GETS;
use super::super::fetch::FIRST_SEND_BUCKETS;
use super::super::rules::{Chain, Effect, MANIFEST, Rule, Selector};

/// Session caps wide enough for the 17-GET cases.
const WIDE_CAPS: Caps = Caps {
    slots: 32,
    window: 2,
};

/// [`CONFIG`] widened for the 17-GET cases: 32 request slots, a window of 2, 64 boxes and a batch of 24.
const WIDE: ClientConfig = ClientConfig {
    caps: WIDE_CAPS,
    fetch: FetchConfig {
        window: 2,
        boxes: 64,
        ..CONFIG.fetch
    },
    batch: 24,
    ..CONFIG
};

/// A receive pool of 112 buffers with 24 reserved for control, so 88 data buffers back [`WIDE`]'s 64 boxes.
fn wide_pool() -> PacketPool<'static> {
    super::super::packet::test_pool(112, 24).unwrap()
}

fn wide_releases() -> Releases {
    Releases::new(32, &mut EngineBudget::new(1 << 20)).unwrap()
}

/// A client under [`WIDE`] over a table of 32 request slots, with `sources` and boot nonce `[0x0C; 16]`.
fn wide_client<'m, D: Datagrams<'m>>(
    pool: &'m PacketPool<'m>,
    releases: &'m Releases,
    transport: D,
    sources: Box<[super::super::upload::SourceSlot<'m>]>,
) -> Client<'m, D> {
    pinned_client_with(pool, releases, transport, WIDE, sources)
}

impl Owner {
    /// A test owner whose session caps and serve core admit 32 requests.
    fn wide(objects: Vec<([u8; 32], Vec<u8>)>) -> Self {
        let serve = ServeConfig {
            slots: 32,
            replies: 32,
            ..SERVE
        };
        Self::sized(objects, [0x0A; 16], WIDE_CAPS, serve)
    }
}

/// A datagram toward the owner as its length and the kind, request and sequence of each of its frames.
type Sent = (usize, Vec<(Kind, u64, u64)>);

/// The kind, request and sequence of each 192-byte frame of `datagram`, which is a whole number of frames.
fn frames_of(datagram: &[u8]) -> Vec<(Kind, u64, u64)> {
    assert_eq!(datagram.len() % HEADER_LEN, 0, "whole frames");
    datagram
        .chunks(HEADER_LEN)
        .map(kind_request_sequence)
        .collect()
}

/// Every datagram in flight toward the owner, taken off the link, as its length and its frames.
fn sent(net: &Rc<RefCell<Net<'_>>>) -> Vec<Sent> {
    take_toward(net, 1)
        .iter()
        .map(|datagram| (datagram.len(), frames_of(datagram)))
        .collect()
}

/// Opens `client`'s session with `owner` over `net`, returning the turn reached; nothing is in flight after.
fn opened<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    owner: &mut Owner,
    owner_end: &mut LinkEnd<'_>,
    net: &Rc<RefCell<Net<'_>>>,
) -> u64 {
    client.session(0);
    let turn = drive(client, owner, owner_end, net, 0, 1_000, active);
    assert_eq!(client.state(), SessionState::Active);
    assert!(take_toward(net, 1).is_empty(), "nothing in flight");
    turn
}

/// Admits `count` GETs of key `[1; 32]` at `now`, which take table slots 0 up of a fresh client, in admission order.
fn gets<'m, D: Datagrams<'m>>(client: &mut Client<'m, D>, count: u16, now: u64) -> Vec<RequestId> {
    let ids: Vec<_> = (0..count)
        .map(|_| client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap())
        .collect();
    assert!(
        ids.iter().map(|id| id.slot()).eq(0..count),
        "premise: {count} GETs at slots 0 up"
    );
    ids
}

/// `K` GET frames handed out in one poll leave in `ceil(K / 8)` datagrams of literal lengths, cut from the block's
/// start, each frame a canonical GET under the next session sequence. A fresh client's requests take table slots 0 up
/// and hand-out starts at slot 0, so hand-out order is slot order, and the request IDs are literal.
#[test]
fn k_gets_of_one_poll_leave_in_the_fewest_datagrams_of_eight() {
    for (k, lengths) in [
        (1, &[192][..]),
        (2, &[384]),
        (8, &[1536]),
        (9, &[1536, 192]),
        (17, &[1536, 1536, 192]),
    ] {
        let pool = wide_pool();
        let releases = wide_releases();
        let (client_end, mut owner_end, net) = network(64, 8400, 21, [Faults::default(); 2]);
        let mut owner = Owner::wide(vec![]);
        let mut client = wide_client(&pool, &releases, client_end, Box::default());
        let now = opened(&mut client, &mut owner, &mut owner_end, &net) * 100;
        gets(&mut client, k, now);
        let report = client.poll(now);
        assert_eq!(report.sent as usize, lengths.len(), "K = {k}");
        let sent = sent(&net);
        let datagrams: Vec<usize> = sent.iter().map(|(len, _)| *len).collect();
        assert_eq!(datagrams, lengths, "K = {k}");
        let frames: Vec<_> = sent.into_iter().flat_map(|(_, frames)| frames).collect();
        let expected: Vec<_> = (0..u64::from(k))
            .map(|n| (Kind::Get, n << 48 | n, 1 + n))
            .collect();
        assert_eq!(frames, expected, "K = {k}");
    }
}

/// Hand-out follows table slots from the cursor, so after the cursor moved to slot 5, nine GETs at slots 0 to 8 are
/// handed out from slot 5 and wrap: the first datagram carries slots 5 to 8 then 0 to 3, and the second slot 4. The
/// order the test claims comes from the requests' slots and the cursor alone. The five requests retired in
/// admission order leave table slots 4 down to 0 to the next five GETs, whose wire slots are 0 up, so an order by
/// wire slot gives another list.
#[test]
fn a_moved_cursor_starts_the_block_at_its_slot() {
    let pool = wide_pool();
    let releases = wide_releases();
    let (client_end, mut owner_end, net) = network(64, 8400, 22, [Faults::default(); 2]);
    let mut owner = Owner::wide(vec![]);
    let mut client = wide_client(&pool, &releases, client_end, Box::default());
    let now = opened(&mut client, &mut owner, &mut owner_end, &net) * 100;
    let first: Vec<_> = (0..5)
        .map(|_| client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap())
        .collect();
    assert_eq!(client.poll(now).sent, 1);
    for id in &first {
        client.cancel(*id);
    }
    assert_eq!(client.poll(now).sent, 5, "five CANCELs, each alone");
    for id in &first {
        assert!(client.retire(*id));
    }
    take_toward(&net, 1);
    let ids: Vec<_> = (0..9)
        .map(|_| client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap())
        .collect();
    let slot_pairs: Vec<(u16, u64)> = ids
        .iter()
        .map(|id| (id.slot(), client.get_wire(*id).unwrap() >> 48))
        .collect();
    assert_eq!(
        slot_pairs[..5],
        [(4, 0), (3, 1), (2, 2), (1, 3), (0, 4)],
        "premise: table slot and wire slot differ, so the two orders differ"
    );
    let cursor = 5;
    let mut order: Vec<_> = ids.clone();
    order.sort_by_key(|id| (id.slot() + 32 - cursor) % 32);
    let slots: Vec<u16> = order.iter().map(|id| id.slot()).collect();
    assert_eq!(
        slots,
        [5, 6, 7, 8, 0, 1, 2, 3, 4],
        "premise: the slots the GETs took"
    );
    assert_eq!(client.poll(now).sent, 2);
    let sent = sent(&net);
    let datagrams: Vec<usize> = sent.iter().map(|(len, _)| *len).collect();
    assert_eq!(datagrams, [1536, 192]);
    let frames: Vec<_> = sent.into_iter().flat_map(|(_, frames)| frames).collect();
    let claimed: Vec<_> = order
        .iter()
        .zip(11..)
        .map(|(id, sequence)| (Kind::Get, client.get_wire(*id).unwrap(), sequence))
        .collect();
    assert_eq!(frames, claimed);
    let literal: Vec<u64> = frames.iter().map(|(_, request, _)| *request).collect();
    assert_eq!(
        literal,
        [
            5 << 48 | 10,
            6 << 48 | 11,
            7 << 48 | 12,
            8 << 48 | 13,
            4 << 48 | 9,
            3 << 48 | 8,
            2 << 48 | 7,
            1 << 48 | 6,
            5,
        ]
    );
}

struct Answered<'m, D> {
    client: Client<'m, D>,
    net: Rc<RefCell<Net<'m>>>,
    ids: Vec<RequestId>,
    starts: Vec<Vec<u8>>,
    now: u64,
}

impl<'m, D: Datagrams<'m>> Answered<'m, D> {
    /// Admits one more GET of the owner's object at `now`.
    fn get(&mut self) -> RequestId {
        self.client
            .get([1; 32], 0, 1 << 20, self.now, 1_000_000)
            .unwrap()
    }
}

fn eight_answered<'m, D: Datagrams<'m>>(
    pool: &'m PacketPool<'m>,
    releases: &'m Releases,
    end: impl FnOnce(LinkEnd<'m>) -> D,
    kept: &[usize],
) -> Answered<'m, D> {
    let (client_end, mut owner_end, net) = network(64, 8400, 23, [Faults::default(); 2]);
    let mut owner = Owner::new(vec![([1; 32], object(10_000, 23))]);
    let config = ClientConfig {
        fetch: FetchConfig {
            window: 2,
            ..CONFIG.fetch
        },
        ..CONFIG
    };
    let mut client = client_with(pool, releases, end(client_end), config);
    let turn = opened(&mut client, &mut owner, &mut owner_end, &net);
    let now = turn * 100;
    let ids: Vec<_> = (0..8)
        .map(|n| {
            let key = if kept.contains(&n) { [1; 32] } else { [2; 32] };
            client.get(key, 0, 1 << 20, now, 1_000_000).unwrap()
        })
        .collect();
    assert!(
        ids.iter().map(|id| id.slot()).eq(0..8),
        "premise: slots 0 to 7"
    );
    assert_eq!(client.poll(now).sent, 1);
    let sent: Vec<_> = net.borrow().peek(1).into_iter().collect();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].len(),
        8 * HEADER_LEN,
        "one packed datagram of eight"
    );
    owner_turn(&mut owner, &mut owner_end, &net, turn + 1);
    let starts = kept
        .iter()
        .map(|&n| take_first(&net, client.get_wire(ids[n]).unwrap()))
        .collect();
    net.borrow_mut().clear(0);
    Answered {
        client,
        net,
        ids,
        starts,
        now: now + 100,
    }
}

/// Cancels the requests at `cancelled`, sends their CANCELs in one poll, which leaves the cursor at slot 0 when slot 7
/// is among them, and retires them in the listed order, so the next GETs take the retired slots in reverse order.
fn cancel_and_retire<'m, D: Datagrams<'m>>(answered: &mut Answered<'m, D>, cancelled: &[usize]) {
    for &n in cancelled {
        answered.client.cancel(answered.ids[n]);
    }
    assert_eq!(
        answered.client.poll(answered.now).sent as usize,
        cancelled.len()
    );
    for &n in cancelled {
        assert!(answered.client.retire(answered.ids[n]));
    }
    take_toward(&answered.net, 1);
}

/// The wire order of three hand-outs, each from slot 0, with the order the test claims taken from the requests'
/// table slots. GET, ACK, GET, GET leaves as one datagram of three GET frames, under sequences s, s + 1 and s + 2, and
/// then the ACK under s + 3: the ACK follows the GET block, numbered when staged. ACK, GET, ACK, GET leaves as the
/// ACK, one datagram of two GET frames and the second ACK. GET, a CANCEL of another request, GET leaves as one
/// 384-byte datagram and then the CANCEL, in one poll. In the poll that takes a leading ACK and then the GET block, the
/// counters move for the GET datagram alone.
#[test]
fn an_ack_or_cancel_handed_out_between_gets_follows_the_get_block() {
    let (pool, board) = (receive_pool(), releases());
    let mut answered = eight_answered(&pool, &board, |end| end, &[1]);
    cancel_and_retire(&mut answered, &[7, 6, 5, 4, 3, 2, 0]);
    let (x, y, z) = (answered.get(), answered.get(), answered.get());
    assert_eq!(
        [x.slot(), answered.ids[1].slot(), y.slot(), z.slot()],
        [0, 1, 2, 3],
        "premise: hand-out from slot 0 is GET, ACK, GET, GET"
    );
    answered.net.borrow_mut().inject(0, &answered.starts[0]);
    assert_eq!(answered.client.poll(answered.now + 100).sent, 2);
    assert_eq!(
        sent(&answered.net),
        [
            (
                576,
                vec![
                    (Kind::Get, 8, 16),
                    (Kind::Get, 2 << 48 | 9, 17),
                    (Kind::Get, 3 << 48 | 10, 18),
                ]
            ),
            (192, vec![(Kind::Ack, 1 << 48 | 1, 19)]),
        ]
    );

    let (pool, board) = (receive_pool(), releases());
    let mut answered = eight_answered(&pool, &board, |end| end, &[0, 2]);
    cancel_and_retire(&mut answered, &[7, 6, 5, 4, 3, 1]);
    let (x, y) = (answered.get(), answered.get());
    assert_eq!(
        [
            answered.ids[0].slot(),
            x.slot(),
            answered.ids[2].slot(),
            y.slot()
        ],
        [0, 1, 2, 3],
        "premise: hand-out from slot 0 is ACK, GET, ACK, GET"
    );
    for start in &answered.starts {
        answered.net.borrow_mut().inject(0, start);
    }
    let before = counters(&answered.client);
    assert_eq!(answered.client.poll(answered.now + 100).sent, 3);
    let after = counters(&answered.client);
    let mut moved = before;
    moved.0[1] += 1;
    moved.1 += 200;
    moved.2[6] += 2;
    assert_eq!(
        after, moved,
        "the GET block taken behind the leading ACK counts one datagram of two and two first sends of 100 µs"
    );
    assert_eq!(
        sent(&answered.net),
        [
            (192, vec![(Kind::Ack, 0, 15)]),
            (
                384,
                vec![(Kind::Get, 1 << 48 | 8, 16), (Kind::Get, 3 << 48 | 9, 17)]
            ),
            (192, vec![(Kind::Ack, 2 << 48 | 2, 18)]),
        ]
    );

    let (pool, board) = (receive_pool(), releases());
    let mut answered = eight_answered(&pool, &board, |end| end, &[]);
    cancel_and_retire(&mut answered, &[7, 6, 5, 4, 3, 2, 0]);
    let (x, y) = (answered.get(), answered.get());
    answered.client.cancel(answered.ids[1]);
    assert_eq!(
        [x.slot(), answered.ids[1].slot(), y.slot()],
        [0, 1, 2],
        "premise: hand-out from slot 0 is GET, CANCEL, GET"
    );
    assert_eq!(answered.client.poll(answered.now + 100).sent, 2);
    assert_eq!(
        sent(&answered.net),
        [
            (384, vec![(Kind::Get, 8, 16), (Kind::Get, 2 << 48 | 9, 17)]),
            (192, vec![(Kind::Cancel, 1 << 48 | 1, 18)]),
        ]
    );
}

/// A client of [`WIDE`] with `sources` over a [`Throttled`] end of a fresh link, its session open with `owner`, with
/// the limits, the owner's link end, the link and the turn.
fn throttled<'m>(
    pool: &'m PacketPool<'m>,
    releases: &'m Releases,
    sources: Box<[super::super::upload::SourceSlot<'m>]>,
    owner: &mut Owner,
    seed: u64,
) -> (
    Client<'m, Throttled<'m>>,
    Rc<Limits>,
    LinkEnd<'m>,
    Rc<RefCell<Net<'m>>>,
    u64,
) {
    throttled_under(WIDE, pool, releases, sources, owner, seed)
}

/// As [`throttled`], with the client under `config`, whose caps are [`WIDE`]'s.
fn throttled_under<'m>(
    config: ClientConfig,
    pool: &'m PacketPool<'m>,
    releases: &'m Releases,
    sources: Box<[super::super::upload::SourceSlot<'m>]>,
    owner: &mut Owner,
    seed: u64,
) -> (
    Client<'m, Throttled<'m>>,
    Rc<Limits>,
    LinkEnd<'m>,
    Rc<RefCell<Net<'m>>>,
    u64,
) {
    let (client_end, mut owner_end, net) = network(64, 8400, seed, [Faults::default(); 2]);
    let (transport, limits) = Throttled::new(client_end);
    let mut client = pinned_client_with(pool, releases, transport, config, sources);
    let turn = opened(&mut client, owner, &mut owner_end, &net);
    (client, limits, owner_end, net, turn)
}

/// Every datagram in flight toward the owner as its length and its frames; the link keeps them.
fn in_flight(net: &Rc<RefCell<Net<'_>>>) -> Vec<Sent> {
    let mut datagrams = Vec::new();
    net.borrow_mut().retain(1, |datagram| {
        datagrams.push((datagram.len(), frames_of(datagram)));
        true
    });
    datagrams
}

/// Seventeen GETs leave as datagrams of 8, 8 and 1 frames; a transport whose allowance takes one datagram takes the
/// first, so the poll reports `(sent, blocked)` of (1, true), and the next poll carries exactly the nine requests of
/// the refused datagrams, each under a fresh sequence, while the eight taken stay sent: the owner admits 17 requests
/// and its serve core counts no duplicate GET, and its session counts no repeated sequence. The counters move for
/// the taken datagram alone: one datagram of eight and eight first sends after the first poll, and the two other
/// datagrams with nine first sends of 500 µs after the second poll, 500 µs later.
#[test]
fn a_refused_datagram_puts_back_exactly_its_frames() {
    let pool = wide_pool();
    let releases = wide_releases();
    let mut owner = Owner::wide(vec![]);
    let (mut client, limits, mut owner_end, net, turn) =
        throttled(&pool, &releases, Box::default(), &mut owner, 24);
    let now = turn * 100;
    gets(&mut client, 17, now);
    limits.allowance.set(Some(1));
    let report = client.poll(now);
    assert_eq!((report.sent, report.blocked), (1, true));
    let taken = in_flight(&net);
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].0, 1536);
    let first: Vec<u64> = taken[0].1.iter().map(|(_, request, _)| *request).collect();
    assert_eq!(first, (0..8).map(|n| n << 48 | n).collect::<Vec<u64>>());
    assert_eq!(
        counters(&client),
        ([0, 0, 0, 0, 0, 0, 0, 1], 0, buckets(&[(0, 8)])),
        "the refused datagrams move no counter"
    );
    limits.allowance.set(None);
    let report = client.poll(now + 500);
    assert_eq!((report.sent, report.blocked), (2, false));
    let rest = in_flight(&net).split_off(1);
    let lengths: Vec<usize> = rest.iter().map(|(len, _)| *len).collect();
    assert_eq!(lengths, [1536, 192]);
    let frames: Vec<_> = rest.into_iter().flat_map(|(_, frames)| frames).collect();
    let expected: Vec<_> = (8..17u64)
        .map(|n| (Kind::Get, n << 48 | n, 10 + n))
        .collect();
    assert_eq!(
        frames, expected,
        "the refused frames, each staged again under a fresh sequence"
    );
    assert_eq!(
        counters(&client),
        ([1, 0, 0, 0, 0, 0, 0, 2], 4_500, buckets(&[(0, 8), (8, 9)])),
        "each put-back GET waited 500 µs for its first taken send"
    );
    assert_eq!(client.fetch_report().get_retries, 0);
    owner_turn(&mut owner, &mut owner_end, &net, turn + 1);
    assert_eq!(owner.serve.report().requests, 17);
    assert_eq!(
        owner.serve.report().duplicates,
        0,
        "no taken GET reached the owner again under a fresh sequence"
    );
    assert_eq!(owner.sessions.report().duplicate, 0);
}

/// A transport that takes only the first datagram of a poll leaves exactly the frames of the rest due: for hand-out
/// GET, ACK, GET, GET the next poll sends only the ACK, and for ACK, GET, ACK, GET it sends the two GETs, packed, and
/// the second ACK. The ACK held behind the GET block never leaves while a GET of its poll is refused.
#[test]
fn a_prefix_taken_leaves_exactly_the_rest_due() {
    for (kept, cancelled, new, expected) in [
        (
            &[1][..],
            &[7, 6, 5, 4, 3, 2, 0][..],
            3,
            vec![(192, vec![(Kind::Ack, 1 << 48 | 1, 20)])],
        ),
        (
            &[0, 2],
            &[7, 6, 5, 4, 3, 1],
            2,
            vec![
                (
                    384,
                    vec![(Kind::Get, 1 << 48 | 8, 19), (Kind::Get, 3 << 48 | 9, 20)],
                ),
                (192, vec![(Kind::Ack, 2 << 48 | 2, 21)]),
            ],
        ),
    ] {
        let (pool, board) = (receive_pool(), releases());
        let limits = Rc::new(Limits::default());
        limits.per_call.set(usize::MAX);
        let end = |end| Throttled {
            end,
            limits: limits.clone(),
        };
        let mut answered = eight_answered(&pool, &board, end, kept);
        cancel_and_retire(&mut answered, cancelled);
        for _ in 0..new {
            answered.get();
        }
        for start in &answered.starts {
            answered.net.borrow_mut().inject(0, start);
        }
        limits.allowance.set(Some(1));
        let report = answered.client.poll(answered.now + 100);
        assert_eq!((report.sent, report.blocked), (1, true), "{kept:?}");
        take_toward(&answered.net, 1);
        limits.allowance.set(None);
        let report = answered.client.poll(answered.now + 200);
        assert_eq!(report.sent as usize, expected.len(), "{kept:?}");
        assert_eq!(sent(&answered.net), expected, "{kept:?}");
        assert_eq!(
            answered.client.poll(answered.now + 300).sent,
            0,
            "{kept:?}: nothing else due"
        );
    }
}

/// With `n` sequences left, a poll that hands out GET, ACK, GET, GET stages its frames in wire order, GET, GET, GET
/// and then the held ACK, puts the first `n` on the link, counts the `4 - n` it could not stage as dropped and ends
/// the session's requests after its sends. At `n` of 1 and 2 the sequence runs out at a GET, and at `n` of 3 at the
/// held ACK.
#[test]
fn a_spent_sequence_sends_the_staged_frames_and_drops_the_rest() {
    let wire = [
        (Kind::Get, 8),
        (Kind::Get, 2 << 48 | 9),
        (Kind::Get, 3 << 48 | 10),
        (Kind::Ack, 1 << 48 | 1),
    ];
    for n in 0..=3u64 {
        let (pool, board) = (receive_pool(), releases());
        let mut answered = eight_answered(&pool, &board, |end| end, &[1]);
        cancel_and_retire(&mut answered, &[7, 6, 5, 4, 3, 2, 0]);
        let new: Vec<_> = (0..3).map(|_| answered.get()).collect();
        answered.net.borrow_mut().inject(0, &answered.starts[0]);
        answered
            .client
            .sessions_mut()
            .set_send(PeerId(0), u64::MAX - n);
        let report = answered.client.poll(answered.now + 100);
        assert_eq!(report.dropped as u64, 4 - n, "n = {n}");
        let sent = sent(&answered.net);
        let lengths: Vec<usize> = sent.iter().map(|(len, _)| *len).collect();
        let packed = [&[][..], &[192], &[384], &[576]][n as usize];
        assert_eq!(lengths, packed, "n = {n}");
        let frames: Vec<_> = sent.into_iter().flat_map(|(_, frames)| frames).collect();
        let expected: Vec<_> = wire[..n as usize]
            .iter()
            .zip(u64::MAX - n..)
            .map(|(&(kind, request), sequence)| (kind, request, sequence))
            .collect();
        assert_eq!(
            frames, expected,
            "n = {n}: the first {n} frames in wire order"
        );
        assert_eq!(
            answered.client.sessions_mut().active(PeerId(0)),
            None,
            "n = {n}"
        );
        for id in new.iter().chain([&answered.ids[1]]) {
            assert_eq!(
                answered.client.outcome(*id),
                Some(Outcome::Failed(Status::SessionMismatch)),
                "n = {n}: the spent sequence ends the session's requests"
            );
        }
    }
}

/// A poll that hands out GET, ACK, GET holds the ACK behind the GET block and allocates nothing: the hold scratch is
/// charged at initialization. The datagrams it sent show that it held a frame: the two GETs packed, then the ACK.
#[test]
fn a_poll_that_holds_a_frame_allocates_nothing() {
    let (pool, board) = (receive_pool(), releases());
    let mut answered = eight_answered(&pool, &board, |end| end, &[1]);
    cancel_and_retire(&mut answered, &[7, 6, 5, 4, 3, 2, 0]);
    for _ in 0..2 {
        answered.get();
    }
    answered.net.borrow_mut().inject(0, &answered.starts[0]);
    let before = crate::instrument::allocations();
    let report = answered.client.poll(answered.now + 100);
    let allocations = crate::instrument::allocations() - before;
    assert_eq!(report.sent, 2);
    assert_eq!(
        sent(&answered.net),
        [
            (384, vec![(Kind::Get, 8, 16), (Kind::Get, 2 << 48 | 9, 17)]),
            (192, vec![(Kind::Ack, 1 << 48 | 1, 18)]),
        ],
        "the ACK handed out between the GETs was held"
    );
    assert_eq!(allocations, 0);
    let probe = crate::instrument::allocations();
    drop(std::hint::black_box(vec![0u8; 1]));
    assert!(
        crate::instrument::allocations() > probe,
        "the counter sees an allocation on this thread"
    );
}

/// The fetch report's GET counters.
fn counters<D>(client: &Client<'_, D>) -> ([u64; MAX_PACKED_GETS], u64, [u64; FIRST_SEND_BUCKETS]) {
    let report = client.fetch_report();
    (
        report.gets_per_datagram,
        report.first_send_us,
        report.first_sends,
    )
}

/// `counts` as a full `first_sends` array.
fn buckets(counts: &[(usize, u64)]) -> [u64; FIRST_SEND_BUCKETS] {
    let mut buckets = [0; FIRST_SEND_BUCKETS];
    for &(at, count) in counts {
        buckets[at] = count;
    }
    buckets
}

/// Turns the link, the client when `polls`, and the test owner every 100 µs from `from_us` to `to_us`, both
/// included, taking the fragments of `ids`.
fn run_between<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    owner: &mut Owner,
    owner_end: &mut LinkEnd<'_>,
    net: &Rc<RefCell<Net<'_>>>,
    (from_us, to_us): (u64, u64),
    polls: bool,
    ids: &[RequestId],
) {
    for now in (from_us..=to_us).step_by(100) {
        net.borrow_mut().advance(now / 100);
        if polls {
            let _ = client.poll(now);
        }
        owner.turn(owner_end, now);
        for id in ids {
            while client.take(*id).is_some() {}
        }
    }
}

/// Drives from `from_us` to `to_us` until every request of `ids` completed, then retires them.
fn settle<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    owner: &mut Owner,
    owner_end: &mut LinkEnd<'_>,
    net: &Rc<RefCell<Net<'_>>>,
    window: (u64, u64),
    ids: &[RequestId],
) {
    run_between(client, owner, owner_end, net, window, true, ids);
    for id in ids {
        assert_eq!(client.outcome(*id), Some(Outcome::Complete));
        assert!(client.retire(*id));
    }
}

/// A scripted history with each counter's expected value in microseconds. A GET admitted and taken in the poll at
/// 1,000, which its caller intended for 900, adds 0 and one entry of `first_sends[0]`: the time runs from admission. GETs admitted at 2,000, 2,100 and 2,200 and taken together at
/// 2,200 add 300 and one entry of `gets_per_datagram[2]`. Three GETs at 3,000 whose datagram the transport refuses
/// move nothing until it takes them at 3,500, which adds 1,500. Three GETs at 4,000 whose call fails move nothing until
/// their retries leave packed at 7,000, which adds 9,000. A GET at 8,000 that the link loses moves
/// `gets_per_datagram[0]` when it is taken and again when its retry is taken at 11,000, and adds one entry to
/// `first_sends` only. A GET that the transport refuses and the application then cancels moves nothing.
#[test]
fn gets_per_datagram_and_first_sends_count_taken_datagrams() {
    let pool = receive_pool();
    let releases = releases();
    let (client_end, mut owner_end, net) = network(64, 8400, 26, [Faults::default(); 2]);
    let mut owner = Owner::new(vec![([1; 32], object(1_000, 26))]);
    let (transport, limits) = Throttled::new(client_end);
    let mut client = client(&pool, &releases, transport);
    let turn = opened(&mut client, &mut owner, &mut owner_end, &net);
    assert!(
        turn * 100 < 1_000,
        "premise: the session opened before 1,000 µs"
    );
    fn get<'m>(client: &mut Client<'m, Throttled<'m>>, now: u64) -> RequestId {
        client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap()
    }
    let mut gets_per_datagram = [0; MAX_PACKED_GETS];

    let one = client
        .get_intended([1; 32], 0, 1 << 20, 900, 1_000, 1_000_000)
        .unwrap();
    assert_eq!(client.poll(1_000).sent, 1);
    gets_per_datagram[0] = 1;
    assert_eq!(
        counters(&client),
        (gets_per_datagram, 0, buckets(&[(0, 1)]))
    );
    settle(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        (1_100, 1_900),
        &[one],
    );

    let three = [2_000, 2_100, 2_200].map(|now| get(&mut client, now));
    assert_eq!(client.poll(2_200).sent, 1);
    gets_per_datagram[2] = 1;
    let mut first_sends = buckets(&[(0, 2), (6, 1), (7, 1)]);
    assert_eq!(counters(&client), (gets_per_datagram, 300, first_sends));
    settle(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        (2_300, 2_900),
        &three,
    );

    let three = [0; 3].map(|_| get(&mut client, 3_000));
    limits.allowance.set(Some(0));
    assert!(client.poll(3_000).blocked);
    assert_eq!(
        counters(&client),
        (gets_per_datagram, 300, first_sends),
        "a refused datagram moves nothing"
    );
    limits.allowance.set(None);
    run_between(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        (3_100, 3_400),
        false,
        &[],
    );
    assert_eq!(client.poll(3_500).sent, 1);
    gets_per_datagram[2] = 2;
    first_sends[8] = 3;
    assert_eq!(counters(&client), (gets_per_datagram, 1_800, first_sends));
    settle(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        (3_600, 3_900),
        &three,
    );

    let three = [0; 3].map(|_| get(&mut client, 4_000));
    limits.fail_next.set(true);
    assert!(client.poll(4_000).failed.is_some());
    assert_eq!(
        counters(&client),
        (gets_per_datagram, 1_800, first_sends),
        "the leading datagram of a failed call moves nothing"
    );
    run_between(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        (4_100, 6_900),
        true,
        &three,
    );
    assert_eq!(counters(&client), (gets_per_datagram, 1_800, first_sends));
    assert_eq!(client.poll(7_000).sent, 1, "the three retries leave packed");
    gets_per_datagram[2] = 3;
    first_sends[11] = 3;
    assert_eq!(counters(&client), (gets_per_datagram, 10_800, first_sends));
    assert_eq!(client.fetch_report().get_retries, 3);
    settle(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        (7_100, 7_900),
        &three,
    );

    let ended = get(&mut client, 7_950);
    limits.allowance.set(Some(0));
    assert!(client.poll(7_950).blocked);
    client.cancel(ended);
    limits.allowance.set(None);
    assert_eq!(client.poll(7_950).sent, 1, "its CANCEL");
    assert!(client.retire(ended));
    assert_eq!(
        counters(&client),
        (gets_per_datagram, 10_800, first_sends),
        "a GET that ends before a taken send records nothing"
    );
    run_between(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        (7_950, 7_950),
        false,
        &[],
    );

    let lost = Rule::new(
        Selector::All(vec![Selector::Kind(Kind::Get), Selector::Toward(1)]),
        Effect::Drop,
    )
    .window(0, 1);
    net.borrow_mut()
        .set_rules(Chain::new(vec![lost], &[], &MANIFEST).unwrap());
    let alone = get(&mut client, 8_000);
    assert_eq!(client.poll(8_000).sent, 1);
    gets_per_datagram[0] = 2;
    first_sends[0] = 3;
    assert_eq!(counters(&client), (gets_per_datagram, 10_800, first_sends));
    run_between(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        (8_100, 10_900),
        true,
        &[alone],
    );
    assert_eq!(
        client.outcome(alone),
        None,
        "premise: the link lost the GET"
    );
    assert_eq!(client.poll(11_000).sent, 1);
    gets_per_datagram[0] = 3;
    assert_eq!(
        counters(&client),
        (gets_per_datagram, 10_800, first_sends),
        "a resent GET adds no first send"
    );
    assert_eq!(client.fetch_report().get_retries, 4);
    settle(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        (11_100, 11_900),
        &[alone],
    );
}

/// The test owner walks every frame of a packed datagram: a 384-byte datagram of two GETs from the client admits
/// both, as two requests and two session admissions, and each completes with exact bytes.
#[test]
fn the_test_owner_admits_both_gets_of_a_packed_datagram() {
    let source = object(1_000, 27);
    let pool = receive_pool();
    let releases = releases();
    let (client_end, mut owner_end, net) = network(64, 8400, 27, [Faults::default(); 2]);
    let mut owner = Owner::new(vec![([1; 32], source.clone())]);
    let mut client = client(&pool, &releases, client_end);
    let turn = opened(&mut client, &mut owner, &mut owner_end, &net);
    let ids: Vec<_> = (0..2)
        .map(|_| {
            client
                .get([1; 32], 0, 1 << 20, turn * 100, 1_000_000)
                .unwrap()
        })
        .collect();
    assert_eq!(client.poll(turn * 100).sent, 1);
    let lengths: Vec<usize> = in_flight(&net).iter().map(|(len, _)| *len).collect();
    assert_eq!(lengths, [384]);
    owner_turn(&mut owner, &mut owner_end, &net, turn + 1);
    assert_eq!(owner.serve.report().requests, 2);
    finish_all(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        turn + 2,
        &ids,
        &source,
    );
    assert_eq!(owner.serve.report().requests, 2);
}

/// Four source slots over `shared`.
fn four_sources(
    shared: &crate::storage::BufferArena<crate::storage::test_platform::TestPlatform>,
) -> Box<[super::super::upload::SourceSlot<'_>]> {
    super::super::memory::sources(shared, 4, &mut EngineBudget::new(1 << 20)).unwrap()
}

/// Behind two packed datagrams of eight GETs a PUT BEGIN counts as handed only when a transport call was given it.
/// A call that carries the two packed datagrams and the BEGIN and takes nothing hands the BEGIN, so the upload ends
/// `Unknown` when its session ends. When six held CANCELs follow the GET block, the refused call carries eight
/// datagrams and stops before the BEGIN, which no call was given, so the upload ends `NotStarted`. The poll stages
/// 22 fetch frames and the BEGIN within its batch of 24.
#[test]
fn a_put_begin_behind_packed_datagrams_is_handed_only_when_a_call_carried_it() {
    for cancelled in [0, 6] {
        let shared = crate::storage::owner_fixture::arena(4);
        let (pool, releases) = (wide_pool(), wide_releases());
        let mut owner = Owner::wide(vec![]);
        let (mut client, limits, _owner_end, net, turn) =
            throttled(&pool, &releases, four_sources(&shared), &mut owner, 28);
        let now = turn * 100;
        let early: Vec<_> = (0..cancelled)
            .map(|_| client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap())
            .collect();
        if cancelled > 0 {
            assert_eq!(client.poll(now).sent, 1);
            take_toward(&net, 1);
            for id in &early {
                client.cancel(*id);
            }
        }
        for _ in 0..16 {
            client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap();
        }
        let put = client
            .put([7; 32], CacheVersion(0), now, 1_000_000)
            .unwrap();
        limits.allowance.set(Some(0));
        limits.offered.borrow_mut().clear();
        assert!(client.poll(now).blocked);
        assert!(take_toward(&net, 1).is_empty());
        let mut carried = vec![1536, 1536];
        carried.extend(if cancelled == 0 {
            vec![HEADER_LEN]
        } else {
            vec![HEADER_LEN; cancelled]
        });
        assert_eq!(
            *limits.offered.borrow(),
            [carried],
            "premise: the one call carried the GET block and then the BEGIN, or the six held CANCELs"
        );
        client.sessions_mut().set_send(PeerId(0), u64::MAX);
        limits.allowance.set(None);
        client.poll(now + 100);
        assert_eq!(
            client.sessions_mut().active(PeerId(0)),
            None,
            "premise: the session ended"
        );
        let expected = if cancelled == 0 {
            UploadOutcome::Unknown
        } else {
            UploadOutcome::NotStarted
        };
        assert_eq!(
            client.put_outcome(put),
            Some(expected),
            "{cancelled} CANCELs"
        );
    }
}

/// A PUT BEGIN that is the only frame of its poll leaves in a call of one datagram, and a call that fails still
/// hands it: the failed call carried the BEGIN, so the upload ends `Unknown` when its session ends, where an upload
/// no call carried ends `NotStarted`. No later call carries a frame of the upload: the BEGIN's retry is not due when
/// the session ends, and the GET whose staging ends the session goes unsent.
#[test]
fn a_failed_call_of_a_lone_put_begin_hands_the_upload() {
    let shared = crate::storage::owner_fixture::arena(4);
    let (pool, releases) = (wide_pool(), wide_releases());
    let mut owner = Owner::wide(vec![]);
    let (mut client, limits, _owner_end, net, turn) =
        throttled(&pool, &releases, four_sources(&shared), &mut owner, 33);
    let now = turn * 100;
    let put = client
        .put([7; 32], CacheVersion(0), now, 1_000_000)
        .unwrap();
    limits.offered.borrow_mut().clear();
    limits.fail_next.set(true);
    let report = client.poll(now);
    assert_eq!(
        (report.sent, report.blocked, report.failed),
        (0, false, Some(Some(libc::EIO)))
    );
    assert_eq!(
        *limits.offered.borrow(),
        [vec![HEADER_LEN]],
        "premise: the failed call carried the BEGIN alone"
    );
    assert!(take_toward(&net, 1).is_empty());
    client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap();
    client.sessions_mut().set_send(PeerId(0), u64::MAX);
    assert!(now + 100 < now + WIDE.upload.retry_us);
    client.poll(now + 100);
    assert_eq!(
        client.sessions_mut().active(PeerId(0)),
        None,
        "premise: the session ended"
    );
    assert_eq!(
        limits.offered.borrow().len(),
        1,
        "premise: no later call carried a frame"
    );
    assert_eq!(client.put_outcome(put), Some(UploadOutcome::Unknown));
}

/// Offering a PUT BEGIN alone to the transport, after a call took the eight datagrams ahead of it, counts as handoff
/// even when the call fails. If the session ends before retry, the client reports `UploadOutcome::Unknown`.
#[test]
fn a_failed_lone_call_of_a_put_begin_behind_taken_datagrams_hands_the_upload() {
    let shared = crate::storage::owner_fixture::arena(4);
    let (pool, releases) = (wide_pool(), wide_releases());
    let mut owner = Owner::wide(vec![]);
    let (mut client, limits, _owner_end, net, turn) =
        throttled(&pool, &releases, four_sources(&shared), &mut owner, 36);
    let now = turn * 100;
    let early: Vec<_> = (0..6)
        .map(|_| client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap())
        .collect();
    assert_eq!(client.poll(now).sent, 1);
    take_toward(&net, 1);
    for id in &early {
        client.cancel(*id);
    }
    for _ in 0..16 {
        client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap();
    }
    let put = client
        .put([7; 32], CacheVersion(0), now, 1_000_000)
        .unwrap();
    limits.offered.borrow_mut().clear();
    limits.fail_after.set(Some(1));
    let report = client.poll(now);
    assert_eq!(
        (report.sent, report.blocked, report.failed),
        (8, false, Some(Some(libc::EIO)))
    );
    let mut ahead = vec![1536, 1536];
    ahead.extend([HEADER_LEN; 6]);
    assert_eq!(
        *limits.offered.borrow(),
        [ahead, vec![HEADER_LEN]],
        "premise: the first call stopped before the BEGIN and the failed call carried it alone"
    );
    assert_eq!(
        take_toward(&net, 1).len(),
        8,
        "premise: the transport took the eight datagrams ahead of the BEGIN"
    );
    client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap();
    client.sessions_mut().set_send(PeerId(0), u64::MAX);
    assert!(now + 100 < now + WIDE.upload.retry_us);
    client.poll(now + 100);
    assert_eq!(
        client.sessions_mut().active(PeerId(0)),
        None,
        "premise: the session ended"
    );
    assert_eq!(
        limits.offered.borrow().len(),
        2,
        "premise: no later call carried a frame"
    );
    assert_eq!(client.put_outcome(put), Some(UploadOutcome::Unknown));
}

/// A PUT DATA fragment behind two packed datagrams of eight GETs leaves in a datagram of its own with its payload,
/// the supplied bytes under the upload's wire request and fragment index, and once the transport took all three datagrams the next poll sends nothing: the taken fragment is not sent again.
/// With a transport that takes every datagram one call carries the three. With one that takes two datagrams a call,
/// the second call carries the fragment's datagram alone, after the two packed datagrams the first call took, and
/// that datagram carries the same payload.
#[test]
fn a_taken_put_data_fragment_behind_packed_datagrams_is_not_sent_again() {
    let whole = vec![1536, 1536, HEADER_LEN + 16 + 8192];
    let cases = [
        (usize::MAX, vec![whole.clone()]),
        (2, vec![whole, vec![HEADER_LEN + 16 + 8192]]),
    ];
    for (per_call, offered) in cases {
        let shared = crate::storage::owner_fixture::arena(4);
        let (pool, releases) = (wide_pool(), wide_releases());
        let mut owner = Owner::wide(vec![]);
        let (mut client, limits, mut owner_end, net, mut turn) =
            throttled(&pool, &releases, four_sources(&shared), &mut owner, 29);
        let key = [7; 32];
        let put = client
            .put(key, CacheVersion(0), turn * 100, 1 << 40)
            .unwrap();
        let wire = client.put_wire(put).unwrap();
        quiet(&mut client, &net, turn);
        let (authority, _) = put_frame(Kind::PutAuthority, &header(Kind::PutAuthority, wire, key));
        deliver(
            &mut client,
            &mut owner,
            &mut owner_end,
            &net,
            authority,
            turn,
        );
        client.prepare(put, 0, PUT_TOTAL, 60_000).unwrap();
        turn += 1;
        quiet(&mut client, &net, turn);
        let prepared = Manifest {
            allocation: PUT_SERIAL,
            metadata_len: 0,
            body_len: PUT_TOTAL,
        };
        let ready = Header {
            status: 0,
            grant: 2,
            ..super::super::serve::manifest_header(Kind::PutReady, wire, key, &prepared)
        };
        turn += 1;
        assert_eq!(
            deliver(&mut client, &mut owner, &mut owner_end, &net, ready, turn).dropped,
            0,
            "premise: the READY is taken"
        );
        take_toward(&net, 1);
        let fragment = object(8192, 29);
        assert!(client.supply(put, 0, &fragment).is_ok());
        let now = turn * 100;
        for _ in 0..16 {
            client.get([1; 32], 0, 1 << 20, now, 1 << 40).unwrap();
        }
        limits.per_call.set(per_call);
        limits.offered.borrow_mut().clear();
        let report = client.poll(now);
        assert_eq!((report.sent, report.blocked), (3, false));
        assert_eq!(*limits.offered.borrow(), offered, "the calls of the poll");
        let taken = take_toward(&net, 1);
        let lengths: Vec<usize> = taken.iter().map(Vec::len).collect();
        assert_eq!(lengths, [1536, 1536, HEADER_LEN + 16 + 8192]);
        let data = parse(Crc32c::detect(), &taken[2], false).unwrap();
        let named = data.header();
        assert_eq!(
            (named.kind, named.request, named.index),
            (Kind::PutData, wire, 0),
            "the third datagram is the upload's first fragment"
        );
        assert_eq!(data.raw_body(), &fragment[..], "with the supplied bytes");
        assert_eq!(client.poll(now + 100).sent, 0, "nothing is due again");
        assert!(take_toward(&net, 1).is_empty());
    }
}

/// A call that takes a prefix of its datagrams is followed, in the same poll, by a call that starts at the first
/// datagram it left: with nine GETs due as datagrams of 8 and 1 and a transport that takes one datagram per call,
/// the first call is given both and the second the lone one, and both leave in that poll.
#[test]
fn a_call_that_takes_a_prefix_is_followed_by_a_call_for_the_rest() {
    let (pool, releases) = (wide_pool(), wide_releases());
    let mut owner = Owner::wide(vec![]);
    let (mut client, limits, _owner_end, net, turn) =
        throttled(&pool, &releases, Box::default(), &mut owner, 30);
    let now = turn * 100;
    gets(&mut client, 9, now);
    limits.offered.borrow_mut().clear();
    limits.per_call.set(1);
    let report = client.poll(now);
    assert_eq!(
        (report.sent, report.blocked, report.failed),
        (2, false, None)
    );
    assert_eq!(*limits.offered.borrow(), [vec![1536, 192], vec![192]]);
    let sent = sent(&net);
    let lengths: Vec<usize> = sent.iter().map(|(len, _)| *len).collect();
    assert_eq!(lengths, [1536, 192]);
    let frames: Vec<_> = sent.into_iter().flat_map(|(_, frames)| frames).collect();
    let expected: Vec<_> = (0..9u64).map(|n| (Kind::Get, n << 48 | n, 1 + n)).collect();
    assert_eq!(frames, expected);
    assert_eq!(
        counters(&client),
        ([1, 0, 0, 0, 0, 0, 0, 1], 0, buckets(&[(0, 9)]))
    );
}

/// A failed call loses its leading datagram alone, and the next call of the same poll starts at the datagram after
/// it: with nine GETs due as datagrams of 8 and 1, a first call that fails loses the eight, and the second call
/// sends the ninth GET. The eight lost GETs move no counter and stay sent, and once the ninth request is cancelled
/// the eight alone retry, packed, one retry interval later.
#[test]
fn a_failed_call_is_followed_by_a_call_for_the_datagrams_after_its_first() {
    let (pool, releases) = (wide_pool(), wide_releases());
    let mut owner = Owner::wide(vec![]);
    let (mut client, limits, _owner_end, net, turn) =
        throttled(&pool, &releases, Box::default(), &mut owner, 31);
    let now = turn * 100;
    let ids = gets(&mut client, 9, now);
    limits.offered.borrow_mut().clear();
    limits.fail_next.set(true);
    let report = client.poll(now);
    assert_eq!(
        (report.sent, report.blocked, report.failed),
        (1, false, Some(Some(libc::EIO)))
    );
    assert_eq!(*limits.offered.borrow(), [vec![1536, 192], vec![192]]);
    assert_eq!(
        sent(&net),
        [(192, vec![(Kind::Get, 8 << 48 | 8, 9)])],
        "the datagram after the lost one left in the same poll"
    );
    assert_eq!(
        counters(&client),
        ([1, 0, 0, 0, 0, 0, 0, 0], 0, buckets(&[(0, 1)])),
        "the lost datagram of eight moves no counter"
    );
    client.cancel(ids[8]);
    assert_eq!(client.poll(now).sent, 1, "the ninth request's CANCEL");
    assert_eq!(
        sent(&net),
        [(192, vec![(Kind::Cancel, 8 << 48 | 8, 10)])],
        "none of the eight lost GETs is due"
    );
    let report = client.poll(now + WIDE.fetch.retry_us);
    assert_eq!((report.sent, report.blocked), (1, false));
    let expected: Vec<_> = (0..8u64)
        .map(|n| (Kind::Get, n << 48 | n, 11 + n))
        .collect();
    assert_eq!(sent(&net), [(1536, expected)]);
    assert_eq!(client.fetch_report().get_retries, 8);
    assert_eq!(
        counters(&client),
        (
            [1, 0, 0, 0, 0, 0, 0, 1],
            24_000,
            buckets(&[(0, 1), (11, 8)])
        ),
        "each lost GET takes its first send when its retry is taken"
    );
}

/// A send call that the transport refuses as recovery due is the last call of its poll, the client offers none of that
/// call's frames a second time, and the frames of the poll that no call carried stay due. Nine GETs leave and are then
/// cancelled, and a tenth GET is admitted, so one poll stages ten frames, each a datagram of its own: nine CANCELs and
/// the GET. A call carries eight datagrams, and the transport's recovery is due at the first call. The refused call
/// loses every datagram it carried, as a failed call loses its leading one: the poll reports the input-output error
/// number, no datagram sent and no refused send, and makes no second call. The two frames that no call carried were
/// refused by nobody: they stay due, and the answer arms no clock, so the client names an immediate wake for them.
/// The case polls at the time that `next_deadline_us` names and at no other: that poll, behind the reclaim that ran
/// the recovery, offers exactly those two, once, each under a fresh sequence. Of the
/// eight refused frames none comes back but by its request's own retry: the poll one retry interval behind the
/// refused one sends the GET's retry alone, and no refused CANCEL is sent again.
///
/// The case rejects a client that loses the refused call's leading datagram alone and calls again in the same poll
/// for the datagrams behind it, which offers them a second time ahead of any recovery. It rejects a client that keeps
/// a refused frame due, whose next poll offers more than the two; a client that drops the two with the refused call;
/// a client that reads the refusal as a send that took nothing, whose poll reports a refused send and no failure; and
/// a client that holds the two frames behind a retry clock, which names a wake one retry interval out and offers them
/// there beside the GET's retry.
#[test]
fn a_call_refused_as_recovery_due_is_the_last_of_its_poll_and_its_frames_are_offered_no_second_time()
 {
    let (pool, releases) = (wide_pool(), wide_releases());
    let mut owner = Owner::wide(vec![]);
    let (mut client, limits, _owner_end, net, turn) =
        throttled(&pool, &releases, Box::default(), &mut owner, 32);
    let now = turn * 100;
    let ids = gets(&mut client, 9, now);
    assert_eq!(client.poll(now).sent, 2, "premise: the nine GETs left");
    assert_eq!(sent(&net).len(), 2);
    for id in &ids {
        client.cancel(*id);
    }
    let fresh = client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap();
    assert_eq!(fresh.slot(), 9, "premise: the tenth request takes slot 9");
    // The ten frames the poll stages: the CANCEL of each of the nine requests and the GET of the tenth.
    let staged: Vec<(Kind, u64)> = (0..9u64)
        .map(|n| (Kind::Cancel, n << 48 | n))
        .chain([(Kind::Get, 9 << 48 | 9)])
        .collect();
    limits.offered.borrow_mut().clear();
    limits.due_after.set(Some(0));
    let report = client.poll(now);
    assert_eq!(
        (report.sent, report.blocked, report.failed),
        (0, false, Some(Some(libc::EIO))),
        "the refused call is a failed send with the input-output number and no refused send"
    );
    assert_eq!(
        *limits.offered.borrow(),
        [vec![HEADER_LEN; 8]],
        "the refused call carried eight of the pass's ten datagrams and is the last call of its poll"
    );
    let refused: Vec<(Kind, u64)> = limits.refused.borrow()[0]
        .iter()
        .flat_map(|datagram| frames_of(datagram))
        .map(|(kind, request, _)| (kind, request))
        .collect();
    let mut left: Vec<(Kind, u64)> = staged
        .iter()
        .filter(|frame| !refused.contains(frame))
        .copied()
        .collect();
    assert_eq!(
        (
            refused.len(),
            refused.iter().all(|frame| staged.contains(frame)),
            left.len()
        ),
        (8, true, 2),
        "the refused call carried eight of the ten staged frames, each once: {refused:?}"
    );
    let wake = client.next_deadline_us();
    assert_eq!(
        wake,
        Some(0),
        "the two frames that no call carried stay due, and the answer arms no clock: the wake is immediate"
    );
    // The refused poll's reclaim ran the recovery, so the transport takes what the poll at the named wake offers. A wake at or before `now` means at once.
    let report = client.poll(wake.map_or(now, |wake| wake.max(now)));
    assert_eq!(
        (report.sent, report.blocked, report.failed),
        (2, false, None)
    );
    assert_eq!(
        limits.offered.borrow()[1..],
        [vec![HEADER_LEN; 2]],
        "the poll behind the recovery offers two datagrams in one call"
    );
    let offered: Vec<_> = sent(&net)
        .into_iter()
        .flat_map(|(_, frames)| frames)
        .collect();
    let sequences: Vec<u64> = offered.iter().map(|(_, _, sequence)| *sequence).collect();
    assert_eq!(
        sequences,
        [20, 21],
        "each under a fresh sequence: the nine GETs took 1 to 9 and the refused poll's ten frames 10 to 19"
    );
    let mut again: Vec<(Kind, u64)> = offered
        .iter()
        .map(|(kind, request, _)| (*kind, *request))
        .collect();
    left.sort_by_key(|(_, request)| *request);
    again.sort_by_key(|(_, request)| *request);
    assert_eq!(
        again, left,
        "exactly the two frames that no call carried, and no frame of the refused call"
    );
    let report = client.poll(now + WIDE.fetch.retry_us);
    assert_eq!(
        (report.sent, report.blocked, report.failed),
        (1, false, None)
    );
    assert_eq!(
        sent(&net),
        [(HEADER_LEN, vec![(Kind::Get, 9 << 48 | 9, 22)])],
        "the GET's retry at its own time is the one frame that comes back, and no refused CANCEL is sent again"
    );
    assert_eq!(client.fetch_report().get_retries, 1);
}

/// A GET admitted behind a pass that ended at a call refused as recovery due leaves at the wake that the client names,
/// and no clock of that answer stands ahead of its deadline. Nine GETs leave and are then cancelled, so one poll stages
/// nine CANCELs, each a datagram of its own. The transport's recovery is due at the first call, which carries eight of
/// them and loses them; the ninth, which no call carried, stays due. The refused poll's reclaim runs the recovery. A
/// GET is then admitted whose wait is a third of the fetch retry interval. The case polls at the time that
/// `next_deadline_us` names and at no other, with no arrival: the wake is immediate, and that poll offers the CANCEL
/// that no call carried and the GET, once, to a transport that takes both. The GET is undecided behind it. At the
/// GET's own deadline, with no reply, the one frame that leaves is the CANCEL of its end, and no refused CANCEL is sent
/// again.
///
/// The case rejects a client that arms its retry clock at the refusal: it names the GET's deadline as its wake, since
/// the clock stands behind it, and the poll there ends the GET as timed out with no GET offered.
#[test]
fn a_get_admitted_behind_a_pass_that_ended_at_a_recovery_due_leaves_at_the_wake_the_client_names() {
    let (pool, releases) = (wide_pool(), wide_releases());
    let mut owner = Owner::wide(vec![]);
    let (mut client, limits, _owner_end, net, turn) =
        throttled(&pool, &releases, Box::default(), &mut owner, 34);
    let now = turn * 100;
    let ids = gets(&mut client, 9, now);
    assert_eq!(client.poll(now).sent, 2, "premise: the nine GETs left");
    assert_eq!(sent(&net).len(), 2);
    for id in &ids {
        client.cancel(*id);
    }
    limits.offered.borrow_mut().clear();
    limits.due_after.set(Some(0));
    let report = client.poll(now);
    assert_eq!(
        (report.sent, report.blocked, report.failed),
        (0, false, Some(Some(libc::EIO))),
        "premise: the refused call is a failed send"
    );
    assert_eq!(
        *limits.offered.borrow(),
        [vec![HEADER_LEN; 8]],
        "premise: the refused call carried eight of the nine CANCELs and is the last call of its poll"
    );
    let refused: Vec<u64> = limits.refused.borrow()[0]
        .iter()
        .flat_map(|datagram| frames_of(datagram))
        .map(|(_, request, _)| request)
        .collect();
    let left: Vec<u64> = (0..9u64)
        .map(|n| n << 48 | n)
        .filter(|request| !refused.contains(request))
        .collect();
    assert_eq!(left.len(), 1, "premise: one CANCEL that no call carried");
    let wait = WIDE.fetch.retry_us / 3;
    let fresh = client.get([1; 32], 0, 1 << 20, now, wait).unwrap();
    assert_eq!(fresh.slot(), 9, "premise: the tenth request takes slot 9");
    let wake = client
        .next_deadline_us()
        .expect("two frames are due, so the client names a wake");
    // No other timer and no arrival brings a poll: the one poll is at the named wake, and a wake at or before `now` means at once.
    let report = client.poll(wake.max(now));
    let mut offered: Vec<(Kind, u64)> = sent(&net)
        .into_iter()
        .flat_map(|(_, frames)| frames)
        .map(|(kind, request, _)| (kind, request))
        .collect();
    offered.sort_by_key(|(_, request)| *request);
    assert_eq!(
        (client.outcome(fresh), offered),
        (
            None,
            vec![(Kind::Cancel, left[0]), (Kind::Get, 9 << 48 | 9)]
        ),
        "the poll at the named wake offers the CANCEL that no call carried and the GET, and the GET is not ended there"
    );
    assert_eq!(
        (report.sent, report.blocked, report.failed, wake),
        (2, false, None, 0),
        "the transport takes both, and the wake was immediate"
    );
    assert_eq!(
        limits.offered.borrow()[1..],
        [vec![HEADER_LEN; 2]],
        "one call of two datagrams"
    );
    let report = client.poll(now + wait);
    assert_eq!(
        client.outcome(fresh),
        Some(Outcome::Failed(Status::TimedOut)),
        "with no reply the GET ends at its own deadline"
    );
    assert_eq!(
        (report.sent, sent(&net)),
        (1, vec![(HEADER_LEN, vec![(Kind::Cancel, 9 << 48 | 9, 21)])]),
        "the CANCEL of that end is the one frame that leaves, and no refused CANCEL is sent again"
    );
}

/// A transport that puts its recovery off is polled without a wait until the recovery runs, and each such poll loses a
/// frame that is due. A pass that ends at a call refused as recovery due arms no clock, and it loses every frame that
/// the call carried, one datagram at least, which comes back only by its request's own retry. Twenty-eight GETs leave
/// and are cancelled, so twenty-eight CANCELs are due, each a datagram of its own, in passes of at most twenty-four.
/// The end puts its recovery off over two reclaims and runs it at the third, so it refuses the first call of three
/// polls. The case polls at each wake that the client names: the first three polls each lose eight CANCELs and name an
/// immediate wake, the fourth, behind the recovery, sends the last four and names no time. Each of the twenty-four
/// refused CANCELs was in one refused call and in no second, and none of them left.
///
/// The case rejects a client that keeps a frame of a refused call due, which is polled without end over an end that
/// never recovers, and one that arms a clock at the refusal, whose first wake lies one retry interval out.
#[test]
fn a_transport_that_defers_its_recovery_is_polled_at_once_until_it_runs_and_each_poll_loses_frames()
{
    let (pool, releases) = (wide_pool(), wide_releases());
    let mut owner = Owner::wide(vec![]);
    let (mut client, limits, _owner_end, net, turn) =
        throttled(&pool, &releases, Box::default(), &mut owner, 35);
    let now = turn * 100;
    let ids = gets(&mut client, 28, now);
    assert_eq!(
        client.poll(now).sent + client.poll(now).sent,
        4,
        "premise: the twenty-eight GETs left"
    );
    take_toward(&net, 1);
    for id in &ids {
        client.cancel(*id);
    }
    limits.offered.borrow_mut().clear();
    limits.defers.set(2);
    limits.due_after.set(Some(0));
    let mut wakes = Vec::new();
    while wakes.len() < 29 && wakes.last().is_none_or(|wake| *wake == Some(0)) {
        let _ = client.poll(now);
        wakes.push(client.next_deadline_us());
    }
    assert_eq!(
        wakes,
        [Some(0), Some(0), Some(0), None],
        "the wake behind each poll: at once while a frame is due, and no time behind the poll that sent the last"
    );
    assert_eq!(
        *limits.offered.borrow(),
        [
            vec![HEADER_LEN; 8],
            vec![HEADER_LEN; 8],
            vec![HEADER_LEN; 8],
            vec![HEADER_LEN; 4]
        ],
        "one call a poll: three refused, and the fourth behind the recovery"
    );
    let refused = limits.refused.borrow();
    let lost = (refused.iter().flatten()).map(|frame| kind_request_sequence(frame));
    let left = sent(&net).into_iter().flat_map(|(_, frames)| frames);
    let (lost, left): (Vec<_>, Vec<_>) = (lost.collect(), left.collect());
    let mut requests: Vec<u64> = (lost.iter().chain(&left))
        .map(|(_, request, _)| *request)
        .collect();
    requests.sort_unstable();
    assert_eq!(
        (lost.len(), left.len(), requests),
        (24, 4, (0..28u64).map(|n| n << 48 | n).collect::<Vec<_>>()),
        "each CANCEL was in one refused call or left once, and none both"
    );
}

/// A HELLO that the transport refuses as recovery due is the last call of its pass: the request frames that are due
/// are not offered behind it. A GET is due on the active session, and the caller opens a fresh session beside it, so
/// the poll sends the HELLO by a call of its own ahead of the request frames. The transport's recovery is due at that
/// call. The opening spends the attempt and drops the frame, as before, and the poll makes no second call: the GET
/// stays due as it stood, and the client names an immediate wake. The poll at that wake, behind the reclaim that ran
/// the recovery, sends the GET.
///
/// The case rejects a pass that goes on to its request frames behind the refused HELLO, which offers the GET into a
/// transport that has answered that it takes nothing, and loses it there.
#[test]
fn a_hello_refused_as_recovery_due_is_the_last_call_of_its_pass() {
    let (pool, releases) = (wide_pool(), wide_releases());
    let mut owner = Owner::wide(vec![]);
    let (mut client, limits, _owner_end, net, turn) =
        throttled(&pool, &releases, Box::default(), &mut owner, 36);
    let now = turn * 100;
    client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap();
    client.session(now);
    limits.offered.borrow_mut().clear();
    limits.due_after.set(Some(0));
    let report = client.poll(now);
    assert_eq!(
        (
            limits.offered.borrow().len(),
            report.sent,
            report.blocked,
            report.failed
        ),
        (1, 0, false, Some(Some(libc::EIO))),
        "the refused HELLO is the one call of its pass, a failed send"
    );
    assert_eq!(
        client.next_deadline_us(),
        Some(0),
        "the GET is due as it stood, with no clock"
    );
    let report = client.poll(now);
    assert_eq!(
        (report.sent, sent(&net)),
        (1, vec![(HEADER_LEN, vec![(Kind::Get, 0, 1)])]),
        "the poll behind the recovery sends the GET, its first offer"
    );
}

/// A call that takes nothing with no error arms the client's retry clock, behind a failed call of the same pass and
/// behind a pass that ended at a call refused as recovery due. Ten GETs leave and are cancelled. In the first pass
/// the transport fails the first call, which loses its leading CANCEL, and takes nothing of the call behind it: the
/// poll reports the failure and the refused send, the nine CANCELs behind the lost one stay due, and the wake is one
/// fetch retry interval out. In the second pass the transport's recovery is due at the first call, which loses eight;
/// the wake is immediate. In the third pass the transport takes nothing of the one CANCEL that is left: the wake is
/// one fetch retry interval behind that poll.
///
/// The case rejects a client that reads the input-output error number of a failed call as the refusal that arms no
/// clock, and one that keeps the note of a refused pass, which holds the clock of the pass behind it back.
#[test]
fn a_call_that_takes_nothing_arms_the_retry_clock_behind_a_failed_call_and_behind_a_refused_pass() {
    let (pool, releases) = (wide_pool(), wide_releases());
    let mut owner = Owner::wide(vec![]);
    let (mut client, limits, _owner_end, net, turn) =
        throttled(&pool, &releases, Box::default(), &mut owner, 37);
    let now = turn * 100;
    let ids = gets(&mut client, 10, now);
    assert_eq!(client.poll(now).sent, 2, "premise: the ten GETs left");
    take_toward(&net, 1);
    for id in &ids {
        client.cancel(*id);
    }
    limits.offered.borrow_mut().clear();
    limits.fail_next.set(true);
    limits.allowance.set(Some(0));
    let report = client.poll(now);
    assert_eq!(
        (report.sent, report.blocked, report.failed),
        (0, true, Some(Some(libc::EIO))),
        "the failed call and, behind it, the call that took nothing"
    );
    assert_eq!(
        (limits.offered.take(), client.next_deadline_us()),
        (
            vec![vec![HEADER_LEN; 8], vec![HEADER_LEN; 8]],
            Some(now + WIDE.fetch.retry_us)
        ),
        "the second call started behind the lost CANCEL, and the clock stands one retry interval out"
    );
    limits.due_after.set(Some(0));
    let report = client.poll(now + 100);
    assert_eq!(
        (report.blocked, report.failed, client.next_deadline_us()),
        (false, Some(Some(libc::EIO)), Some(0)),
        "the pass that ended at a recovery that is due arms no clock"
    );
    let report = client.poll(now + 200);
    assert_eq!(
        (report.sent, report.blocked, report.failed),
        (0, true, None),
        "the transport takes nothing of the CANCEL that is left"
    );
    assert_eq!(
        (limits.offered.take(), client.next_deadline_us()),
        (
            vec![vec![HEADER_LEN; 8], vec![HEADER_LEN]],
            Some(now + 200 + WIDE.fetch.retry_us)
        ),
        "and the clock stands one retry interval behind that poll"
    );
    assert!(take_toward(&net, 1).is_empty(), "no CANCEL left");
}

/// A call that the transport refuses as recovery due behind a prefix that an earlier call of the same poll took keeps
/// the prefix and loses what it carried. Seventeen GETs are due as datagrams of 8, 8 and 1 frames. The transport takes
/// one datagram of the first call, and its recovery is due at the next call, which carries the two datagrams behind the
/// taken one. The poll counts the one datagram sent and reports the input-output error number and no refused send, and
/// no third call follows. The poll 500 µs later, behind the reclaim that ran the recovery and ahead of every GET's
/// retry time, makes no call. One retry interval behind the first poll each of the seventeen GETs, which no reply
/// answered, leaves as a counted retry under a fresh sequence.
///
/// The case rejects a client that calls a third time for the lone datagram behind the refused call's leading one, and
/// a client that keeps the nine refused GETs due, whose next poll offers them.
#[test]
fn a_call_refused_as_recovery_due_behind_a_taken_prefix_keeps_the_prefix_and_loses_what_it_carried()
{
    let (pool, releases) = (wide_pool(), wide_releases());
    let mut owner = Owner::wide(vec![]);
    let (mut client, limits, _owner_end, net, turn) =
        throttled(&pool, &releases, Box::default(), &mut owner, 33);
    let now = turn * 100;
    gets(&mut client, 17, now);
    limits.offered.borrow_mut().clear();
    limits.per_call.set(1);
    limits.due_after.set(Some(1));
    let report = client.poll(now);
    assert_eq!(
        (report.sent, report.blocked, report.failed),
        (1, false, Some(Some(libc::EIO))),
        "the taken datagram counts, and the refused call is a failed send with the input-output number"
    );
    assert_eq!(
        *limits.offered.borrow(),
        [vec![1536, 1536, 192], vec![1536, 192]],
        "the refused call is the last of its poll, and no call offers a datagram of it again"
    );
    let taken: Vec<u64> = sent(&net)
        .into_iter()
        .flat_map(|(_, frames)| frames)
        .map(|(_, request, _)| request)
        .collect();
    assert_eq!(
        taken,
        (0..8).map(|n| n << 48 | n).collect::<Vec<u64>>(),
        "the prefix that the transport took left"
    );
    limits.per_call.set(usize::MAX);
    // The refused poll's reclaim ran the recovery, so the transport takes what this poll offers.
    let report = client.poll(now + 500);
    assert_eq!(
        (
            report.sent,
            report.blocked,
            report.failed,
            limits.offered.borrow().len()
        ),
        (0, false, None, 2),
        "the poll behind the recovery makes no call, since no refused frame is due"
    );
    let report = client.poll(now + WIDE.fetch.retry_us);
    assert_eq!(
        (report.sent, report.blocked, report.failed),
        (3, false, None)
    );
    let frames: Vec<_> = sent(&net)
        .into_iter()
        .flat_map(|(_, frames)| frames)
        .collect();
    let expected: Vec<_> = (0..17u64)
        .map(|n| (Kind::Get, n << 48 | n, 18 + n))
        .collect();
    assert_eq!(
        frames, expected,
        "each GET's retry is a fresh frame under a fresh sequence at its own time"
    );
    assert_eq!(client.fetch_report().get_retries, 17);
}

/// How the last call of a pass ends that leaves frames with the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// The transport refuses the call as recovery due: the frames that it carried are lost, and no call carried the
    /// frames behind it.
    RecoveryDue,
    /// The call takes nothing with no error, so its frames and the frames behind it stay with the client.
    TookNothing,
}

const ROADS: [Left; 2] = [Left::RecoveryDue, Left::TookNothing];

/// The words of a READY whose owner takes a PREPARE with its BEGIN: an upload of two fragments or more whose lengths
/// are given ahead of its BEGIN's first send then has the two due as a pair, with no fragment ahead.
const LENGTHS_AHEAD: (u16, u16) = (0, 1 << 8 | 1);

/// The kind of each frame in flight toward the owner, taken off the link.
fn kinds_sent(net: &Rc<RefCell<Net<'_>>>) -> Vec<Kind> {
    let frames = sent(net).into_iter().flat_map(|(_, frames)| frames);
    frames.map(|(kind, _, _)| kind).collect()
}

/// [`WIDE`] with an upload that may be sent once and resent once, and a batch of `batch`.
fn one_resend(batch: u32) -> ClientConfig {
    ClientConfig {
        upload: super::super::upload::UploadConfig {
            attempts: 1,
            ..WIDE.upload
        },
        batch,
        ..WIDE
    }
}

/// Behind a call refused as recovery due, a PREPARE waits for the upload's retry with the BEGIN that the call lost,
/// and it never goes alone; behind a call that took nothing, both frames are due again, as before this case. Seven
/// GETs leave and are cancelled, and an upload's lengths are given ahead of its BEGIN's first send, so one pass stages
/// nine datagrams: seven CANCELs, the BEGIN and the PREPARE. The first call carries eight, the BEGIN last. The upload
/// may be sent once and resent once.
///
/// - `RecoveryDue`: the transport refuses that call as recovery due, which loses the BEGIN, and no call carries the
///   PREPARE. The pair waits for the upload's retry: the poll 100 µs later offers nothing, the poll at the retry
///   offers the BEGIN and the PREPARE, and one retry interval behind that the upload ends `Unknown`.
/// - `TookNothing`: the transport takes the eight and takes nothing of the call for the PREPARE, its ring full. Both
///   frames are due again, the BEGIN ahead of the PREPARE: the poll 100 µs later offers both, and the ring takes the
///   BEGIN and is full again at the PREPARE; the poll 100 µs behind that one offers both again, and the ring takes
///   both. Two full rings in a row used no send: that pair is the first send that counts, the retry one interval
///   behind it offers the pair, and the upload ends `Unknown` one interval behind that.
///
/// Where the caller cancels the upload behind the first pass, the next poll offers one PUT CANCEL on both roads.
///
/// The case rejects an upload whose PREPARE goes alone, or with a fresh BEGIN, behind a BEGIN that a call refused as
/// recovery due lost; one whose PREPARE goes alone behind a full ring, with no BEGIN ahead of it; one that counts a
/// send for a full ring; and one whose cancel stages a PUT CANCEL for each frame of the pair.
#[test]
fn behind_recovery_due_a_prepare_waits_for_the_retry_with_the_begin_that_its_call_lost() {
    let retry_us = WIDE.upload.retry_us;
    for (road, cancels) in ROADS
        .into_iter()
        .flat_map(|road| [(road, false), (road, true)])
    {
        let (pool, releases) = (wide_pool(), wide_releases());
        let mut owner = Owner::wide(vec![]);
        owner.ready_words = LENGTHS_AHEAD;
        let (mut client, limits, _owner_end, net, turn) = throttled_under(
            one_resend(WIDE.batch),
            &pool,
            &releases,
            Box::default(),
            &mut owner,
            41,
        );
        let now = turn * 100;
        let pads = gets(&mut client, 7, now);
        assert_eq!(client.poll(now).sent, 1, "premise: the seven GETs left");
        take_toward(&net, 1);
        for id in &pads {
            client.cancel(*id);
        }
        let put = client
            .put([7; 32], CacheVersion(0), now, 1_000_000)
            .unwrap();
        (client.prepare(put, 0, 20_000, 60_000)).expect("the owner takes a PREPARE with its BEGIN");
        limits.offered.borrow_mut().clear();
        match road {
            Left::RecoveryDue => limits.due_after.set(Some(0)),
            Left::TookNothing => limits.allowance.set(Some(8)),
        }
        let _ = client.poll(now);
        limits.allowance.set(None);
        let (calls, carried) = match road {
            Left::RecoveryDue => {
                let refused = limits.refused.borrow();
                let kinds = refused[0]
                    .iter()
                    .map(|frame| kind_request_sequence(frame).0);
                (vec![vec![HEADER_LEN; 8]], kinds.collect::<Vec<_>>())
            }
            Left::TookNothing => (
                vec![vec![HEADER_LEN; 8], vec![HEADER_LEN]],
                kinds_sent(&net),
            ),
        };
        let mut eight = vec![Kind::Cancel; 7];
        eight.push(Kind::PutBegin);
        assert_eq!(
            (limits.offered.take(), carried),
            (calls, eight),
            "{road:?}: premise: the first call carried seven CANCELs and the BEGIN, and no call took the PREPARE"
        );
        if cancels {
            client.cancel(put);
            let _ = client.poll(now + 100);
            assert_eq!(
                kinds_sent(&net),
                [Kind::PutCancel],
                "{road:?}: the cancelled upload stages one PUT CANCEL"
            );
            continue;
        }
        // The poll 100 µs later. On the road of the full ring the ring takes one datagram and is full again.
        if road == Left::TookNothing {
            limits.allowance.set(Some(1));
        }
        let _ = client.poll(now + 100);
        limits.allowance.set(None);
        let (left, calls) = match road {
            Left::RecoveryDue => (vec![], vec![]),
            Left::TookNothing => (
                vec![Kind::PutBegin],
                vec![vec![HEADER_LEN; 2], vec![HEADER_LEN]],
            ),
        };
        assert_eq!(
            (kinds_sent(&net), limits.offered.take()),
            (left, calls),
            "{road:?}: nothing behind a lost BEGIN; behind a full ring the BEGIN ahead of the PREPARE"
        );
        let counted = match road {
            Left::RecoveryDue => now,
            Left::TookNothing => {
                let _ = client.poll(now + 200);
                assert_eq!(
                    kinds_sent(&net),
                    [Kind::PutBegin, Kind::PutPrepare],
                    "{road:?}: behind two full rings the pair leaves, the first send that counts"
                );
                now + 200
            }
        };
        let _ = client.poll(counted + retry_us - 1);
        assert_eq!(kinds_sent(&net), [], "{road:?}: nothing ahead of the retry");
        let _ = client.poll(counted + retry_us);
        assert_eq!(
            (kinds_sent(&net), client.put_outcome(put)),
            (vec![Kind::PutBegin, Kind::PutPrepare], None),
            "{road:?}: the retry offers the pair, the one resend that the budget allows"
        );
        let _ = client.poll(counted + 2 * retry_us);
        assert_eq!(
            (kinds_sent(&net), client.put_outcome(put)),
            (vec![], Some(UploadOutcome::Unknown)),
            "{road:?}: the upload ends one retry interval behind its resend"
        );
    }
}

/// A BEGIN that the pass's budget cut from its PREPARE, and that its call lost, waits for the upload's retry with
/// its PREPARE, and the lost send counts. A batch of one stages the BEGIN alone. The transport loses the call that
/// carries it: on one road it refuses the call as recovery due, on the other it fails the call. No PREPARE goes
/// behind it: the poll 100 µs later offers nothing. At the upload's retry the BEGIN goes again, and its PREPARE in
/// the poll behind it. The upload may be sent once and resent once, and the lost BEGIN was its first send: one retry
/// interval behind the resent pair the upload ends `Unknown`.
///
/// The case rejects an upload that reads a lost BEGIN as one that the transport took, whose next poll offers the
/// PREPARE alone, which an owner that no BEGIN reached drops, a send spent for nothing; and one that counts no send for
/// the lost BEGIN, which stands undecided where its budget ended it.
#[test]
fn a_begin_cut_from_its_prepare_that_its_call_lost_waits_for_the_retry_and_counts_one_send() {
    let retry_us = WIDE.upload.retry_us;
    for fails in [false, true] {
        let (pool, releases) = (wide_pool(), wide_releases());
        let mut owner = Owner::wide(vec![]);
        owner.ready_words = LENGTHS_AHEAD;
        let (mut client, limits, _owner_end, net, turn) = throttled_under(
            one_resend(1),
            &pool,
            &releases,
            Box::default(),
            &mut owner,
            44,
        );
        let now = turn * 100;
        let put = client
            .put([7; 32], CacheVersion(0), now, 1_000_000)
            .unwrap();
        (client.prepare(put, 0, 20_000, 60_000)).expect("the owner takes a PREPARE with its BEGIN");
        limits.offered.borrow_mut().clear();
        match fails {
            false => limits.due_after.set(Some(0)),
            true => limits.fail_next.set(true),
        }
        let report = client.poll(now);
        assert_eq!(
            (limits.offered.take(), report.sent, report.failed),
            (vec![vec![HEADER_LEN]], 0, Some(Some(libc::EIO))),
            "failed: {fails}: premise: the one call carried the BEGIN alone and lost it"
        );
        let _ = client.poll(now + 100);
        assert_eq!(
            (kinds_sent(&net), limits.offered.take()),
            (vec![], vec![]),
            "failed: {fails}: no PREPARE goes behind the lost BEGIN"
        );
        let _ = client.poll(now + retry_us - 1);
        assert_eq!(
            kinds_sent(&net),
            [],
            "failed: {fails}: nothing ahead of the retry"
        );
        let (_, _) = (client.poll(now + retry_us), client.poll(now + retry_us));
        assert_eq!(
            (kinds_sent(&net), client.put_outcome(put)),
            (vec![Kind::PutBegin, Kind::PutPrepare], None),
            "failed: {fails}: the retry offers the BEGIN and, in the poll behind it, the PREPARE"
        );
        let _ = client.poll(now + 2 * retry_us);
        assert_eq!(
            (kinds_sent(&net), client.put_outcome(put)),
            (vec![], Some(UploadOutcome::Unknown)),
            "failed: {fails}: the lost BEGIN was the first send, so the upload ends one retry interval behind its resend"
        );
    }
}

/// An upload whose BEGIN a call carried stays handed where the transport took nothing of that call: the put-back
/// gives the BEGIN's send back and keeps the word that a call was offered it, since that call may have shown the
/// frame to the owner. The transport takes nothing of the one call that carries the BEGIN. A cancel behind it then
/// queues a PUT CANCEL and leaves the upload undecided, and the upload's deadline ends it `Unknown`; neither ends it
/// `NotStarted`, which is the end of an upload that no call was offered.
///
/// The case rejects a put-back that takes the hand-over back with the send.
#[test]
fn an_upload_whose_begin_a_call_carried_and_left_stays_handed() {
    for cancels in [false, true] {
        let (pool, releases) = (wide_pool(), wide_releases());
        let mut owner = Owner::wide(vec![]);
        let (mut client, limits, _owner_end, net, turn) =
            throttled(&pool, &releases, Box::default(), &mut owner, 45);
        let now = turn * 100;
        let put = client.put([7; 32], CacheVersion(0), now, 10_000).unwrap();
        limits.offered.borrow_mut().clear();
        limits.allowance.set(Some(0));
        assert!(client.poll(now).blocked);
        assert_eq!(
            limits.offered.take(),
            [vec![HEADER_LEN]],
            "premise: the one call carried the BEGIN, and the transport took nothing"
        );
        limits.allowance.set(None);
        if cancels {
            client.cancel(put);
            assert_eq!(client.put_outcome(put), None, "a cancel: undecided");
            let _ = client.poll(now + 100);
            assert_eq!(
                kinds_sent(&net),
                [Kind::PutCancel],
                "a cancel: the PUT CANCEL of an upload that a call was offered"
            );
        } else {
            limits.allowance.set(Some(0));
            let _ = client.poll(now + 10_000);
            assert_eq!(
                client.put_outcome(put),
                Some(UploadOutcome::Unknown),
                "the deadline: the owner may have seen the upload"
            );
        }
    }
}

/// A pair that no call took gives its one send back once, and a BEGIN that the pass's budget cut from its PREPARE,
/// which took no send, gives none back: the upload's count of sends reads as ahead of the staging, so a silent owner
/// sees the offers that the resend budget allows and no more. The upload may be sent once and resent once. Its pair
/// leaves, and at its retry the pass stages CANCELs of GETs that left ahead of the upload's frames, so the first call
/// carries eight CANCELs and no frame of the upload. On one road the transport refuses that call as recovery due, on
/// the other it takes nothing. Row `pair`: the pass staged the BEGIN and the PREPARE behind eight CANCELs. Row `cut`:
/// a batch of ten staged nine CANCELs and the BEGIN alone. The polls behind the refused pass offer the upload's
/// frames again, and one retry interval behind that offer the upload ends `Unknown`, with two BEGINs on the link in
/// all.
///
/// The case rejects a put-back that gives a send back for each header of the pair, and one that gives a send back
/// for a BEGIN whose staging took none: either forgets the first send, so the upload is offered a third time and
/// stands undecided where its budget ended it.
#[test]
fn a_control_frame_that_no_call_took_gives_back_the_one_send_its_staging_took_and_no_more() {
    for ((row, batch, pads), road) in [("pair", 24, 8), ("cut", 10, 9)]
        .into_iter()
        .flat_map(|row| ROADS.map(|road| (row, road)))
    {
        let config = one_resend(batch);
        let (pool, releases) = (wide_pool(), wide_releases());
        let mut owner = Owner::wide(vec![]);
        owner.ready_words = LENGTHS_AHEAD;
        let (mut client, limits, _owner_end, net, turn) =
            throttled_under(config, &pool, &releases, Box::default(), &mut owner, 42);
        let now = turn * 100;
        let pads = gets(&mut client, pads, now);
        let put = client
            .put([7; 32], CacheVersion(0), now, 1_000_000)
            .unwrap();
        (client.prepare(put, 0, 20_000, 60_000)).expect("the owner takes a PREPARE with its BEGIN");
        // The first offer: the GETs and the pair, over two polls where the batch leaves the PREPARE to the second.
        let (_, _) = (client.poll(now), client.poll(now));
        let begins = |net: &Rc<RefCell<Net<'_>>>| {
            let begin = |kind: &Kind| *kind == Kind::PutBegin;
            kinds_sent(net).iter().filter(|kind| begin(kind)).count()
        };
        let mut offers = begins(&net);
        assert_eq!(offers, 1, "{row}, {road:?}: premise: the pair left once");
        let retry = now + config.upload.retry_us;
        for id in &pads {
            client.cancel(*id);
        }
        limits.offered.borrow_mut().clear();
        match road {
            Left::RecoveryDue => limits.due_after.set(Some(0)),
            Left::TookNothing => limits.allowance.set(Some(0)),
        }
        let _ = client.poll(retry);
        limits.allowance.set(None);
        assert_eq!(
            (&*limits.offered.borrow(), begins(&net)),
            (&vec![vec![HEADER_LEN; 8]], 0),
            "{row}, {road:?}: premise: the one call carried eight CANCELs, and no call took a frame of the upload"
        );
        // The offers behind the refused pass: a BEGIN that the batch cuts from its PREPARE leaves it to the next poll.
        let (_, _) = (client.poll(retry + 100), client.poll(retry + 100));
        offers += begins(&net);
        let _ = client.poll(retry + 100 + config.upload.retry_us);
        offers += begins(&net);
        assert_eq!(
            (offers, client.put_outcome(put)),
            (2, Some(UploadOutcome::Unknown)),
            "{row}, {road:?}: the BEGINs that a call carried, and the upload's end one retry interval behind its resend"
        );
    }
}

/// A PUT DATA frame that no call took goes again under the count of the sends that stood before it. An upload's one
/// supplied fragment leaves once. At the upload's retry the fragment is due again with the PREPARE, behind eight
/// CANCELs of GETs that left, so the first call carries the eight CANCELs. On one road the transport refuses that call
/// as recovery due, on the other it takes nothing. The next poll offers the fragment again, and the transport is told
/// one earlier send of it.
///
/// The case rejects a put-back that keeps the count of the staging that no call took: the fragment then goes out as
/// sent twice before.
#[test]
fn a_put_data_frame_that_no_call_took_goes_again_under_the_count_of_its_earlier_sends() {
    const DATA: usize = HEADER_LEN + 16 + 8192;
    for road in ROADS {
        let shared = crate::storage::owner_fixture::arena(4);
        let (pool, releases) = (wide_pool(), wide_releases());
        let mut owner = Owner::wide(vec![]);
        let (mut client, limits, mut owner_end, net, mut turn) =
            throttled(&pool, &releases, four_sources(&shared), &mut owner, 43);
        let key = [7; 32];
        let put = client
            .put(key, CacheVersion(0), turn * 100, 1 << 40)
            .unwrap();
        let wire = client.put_wire(put).unwrap();
        quiet(&mut client, &net, turn);
        let (authority, _) = put_frame(Kind::PutAuthority, &header(Kind::PutAuthority, wire, key));
        deliver(
            &mut client,
            &mut owner,
            &mut owner_end,
            &net,
            authority,
            turn,
        );
        client.prepare(put, 0, PUT_TOTAL, 60_000).unwrap();
        turn += 1;
        quiet(&mut client, &net, turn);
        let prepared = Manifest {
            allocation: PUT_SERIAL,
            metadata_len: 0,
            body_len: PUT_TOTAL,
        };
        let ready = Header {
            status: 0,
            grant: 2,
            ..super::super::serve::manifest_header(Kind::PutReady, wire, key, &prepared)
        };
        turn += 1;
        assert_eq!(
            deliver(&mut client, &mut owner, &mut owner_end, &net, ready, turn).dropped,
            0,
            "{road:?}: premise: the READY is taken"
        );
        take_toward(&net, 1);
        assert!(client.supply(put, 0, &object(8192, 29)).is_ok());
        let now = turn * 100;
        let pads: Vec<_> = (0..8)
            .map(|_| client.get([1; 32], 0, 1 << 20, now, 1 << 40).unwrap())
            .collect();
        // The earlier sends that the transport was told of each PUT DATA datagram, over the calls since the last reading.
        let told = || {
            let (offered, counted) = (limits.offered.take(), limits.counted.take());
            let calls = offered.iter().zip(&counted);
            let datagrams = calls.flat_map(|(lengths, resends)| lengths.iter().zip(resends));
            let data = datagrams.filter(|(length, _)| **length == DATA);
            data.map(|(_, resends)| *resends).collect::<Vec<u8>>()
        };
        let _ = told();
        let _ = client.poll(now);
        assert_eq!(told(), [0], "{road:?}: premise: the fragment's first send");
        take_toward(&net, 1);
        for id in &pads {
            client.cancel(*id);
        }
        match road {
            Left::RecoveryDue => limits.due_after.set(Some(0)),
            Left::TookNothing => limits.allowance.set(Some(0)),
        }
        let retry = now + WIDE.upload.retry_us;
        let _ = client.poll(retry);
        limits.allowance.set(None);
        assert_eq!(
            (&*limits.offered.borrow(), take_toward(&net, 1).len()),
            (&vec![vec![HEADER_LEN; 8]], 0),
            "{road:?}: premise: the one call carried eight CANCELs, and no call took the fragment"
        );
        let _ = told();
        let _ = client.poll(retry + 100);
        assert_eq!(
            told(),
            [1],
            "{road:?}: the fragment that no call took goes again as sent once before"
        );
    }
}

/// A poll whose hand-out is GET, 22 CANCELs of other requests, GET holds the 22 CANCELs and sends them after the two
/// GETs, packed, in hand-out order, each under the sequence it took when staged, and allocates nothing: the 24 frames
/// fill the batch, and the hold scratch holds every CANCEL. The hand-out starts at the cursor, slot 23, where the
/// first new GET sits, wraps to the cancelled requests at slots 0 to 21, and ends at the second new GET at slot 22.
/// With the second new GET cancelled as well, the hand-out is one GET and 23 CANCELs, the most frames a batch of 24
/// holds behind a GET, and the poll sends the lone GET and then the 23 CANCELs in order, again allocating nothing.
#[test]
fn a_poll_holds_every_frame_handed_out_between_its_gets_in_order() {
    for lone in [false, true] {
        let (pool, releases) = (wide_pool(), wide_releases());
        let (client_end, mut owner_end, net) = network(64, 8400, 32, [Faults::default(); 2]);
        let mut owner = Owner::wide(vec![]);
        let mut client = wide_client(&pool, &releases, client_end, Box::default());
        let now = opened(&mut client, &mut owner, &mut owner_end, &net) * 100;
        let ids = gets(&mut client, 23, now);
        assert_eq!(client.poll(now).sent, 3);
        client.cancel(ids[22]);
        assert_eq!(client.poll(now).sent, 1, "the CANCEL of slot 22");
        assert!(client.retire(ids[22]));
        take_toward(&net, 1);
        let y = client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap();
        let x = client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap();
        assert_eq!(
            (x.slot(), y.slot()),
            (23, 22),
            "premise: from the cursor at slot 23 the hand-out is x, slots 0 to 21, y"
        );
        let mut block = vec![(Kind::Get, client.get_wire(x).unwrap(), 25)];
        let mut cancelled = ids[..22].to_vec();
        if lone {
            cancelled.push(y);
        } else {
            block.push((Kind::Get, client.get_wire(y).unwrap(), 26));
        }
        let held = 25 + block.len() as u64;
        let mut expected = vec![(block.len() * HEADER_LEN, block)];
        for (id, sequence) in cancelled.iter().zip(held..) {
            expected.push((
                192,
                vec![(Kind::Cancel, client.get_wire(*id).unwrap(), sequence)],
            ));
            client.cancel(*id);
        }
        let before = crate::instrument::allocations();
        let report = client.poll(now);
        let allocations = crate::instrument::allocations() - before;
        assert_eq!(report.sent as usize, expected.len(), "lone {lone}");
        assert_eq!(expected.len(), if lone { 24 } else { 23 });
        assert_eq!(sent(&net), expected, "lone {lone}");
        assert_eq!(allocations, 0, "lone {lone}");
    }
}

/// The first-send histogram at its edges, each GET refused once and taken by a later poll so its wait is exact. A
/// wait of `2^23 - 1` µs counts in bucket 22, and waits of `2^23` and `2^24` µs both count in bucket 23, the last.
/// A poll at a time below the GET's admission records a wait of 0 in bucket 0. Two GETs that each waited `2^63` µs
/// leave in one packed datagram, count twice in the last bucket, and their sum of `2^64` holds `first_send_us` at
/// `u64::MAX`. The GET retry interval and each GET's wait are `u64::MAX`, so no retry and no deadline falls in the
/// history.
#[test]
fn first_sends_clamp_at_the_last_bucket_and_the_sum_saturates() {
    let (pool, releases) = (receive_pool(), releases());
    let (client_end, mut owner_end, net) = network(64, 8400, 33, [Faults::default(); 2]);
    let mut owner = Owner::new(vec![]);
    let (transport, limits) = Throttled::new(client_end);
    let config = ClientConfig {
        fetch: FetchConfig {
            retry_us: u64::MAX,
            ..CONFIG.fetch
        },
        ..CONFIG
    };
    let mut client = client_with(&pool, &releases, transport, config);
    let mut now = opened(&mut client, &mut owner, &mut owner_end, &net) * 100;
    let mut sum = 0u64;
    let mut first_sends = [0; FIRST_SEND_BUCKETS];
    // Ends `id` and frees its boxes for the next GET: its CANCEL leaves alone and moves no GET counter.
    fn end<'m>(client: &mut Client<'m, Throttled<'m>>, id: RequestId, now: u64) {
        client.cancel(id);
        assert_eq!(client.poll(now).sent, 1, "the CANCEL");
        assert!(client.retire(id));
    }
    for (wait, bucket) in [((1 << 23) - 1, 22), (1 << 23, 23), (1 << 24, 23)] {
        let id = client.get([1; 32], 0, 1 << 20, now, u64::MAX).unwrap();
        limits.allowance.set(Some(0));
        assert!(client.poll(now).blocked);
        limits.allowance.set(None);
        now += wait;
        assert_eq!(client.poll(now).sent, 1, "wait {wait}");
        sum += wait;
        first_sends[bucket] += 1;
        let report = client.fetch_report();
        assert_eq!(
            (report.first_send_us, report.first_sends),
            (sum, first_sends),
            "wait {wait}"
        );
        end(&mut client, id, now);
    }

    let id = client.get([1; 32], 0, 1 << 20, now, u64::MAX).unwrap();
    assert_eq!(
        client.poll(now - 1_000).sent,
        1,
        "a poll below the admission"
    );
    first_sends[0] += 1;
    let report = client.fetch_report();
    assert_eq!(
        (report.first_send_us, report.first_sends),
        (sum, first_sends)
    );
    end(&mut client, id, now);

    for _ in 0..2 {
        client.get([1; 32], 0, 1 << 20, now, u64::MAX).unwrap();
    }
    limits.allowance.set(Some(0));
    assert!(client.poll(now).blocked);
    limits.allowance.set(None);
    assert_eq!(client.poll(now + (1 << 63)).sent, 1, "one packed datagram");
    first_sends[23] += 2;
    let report = client.fetch_report();
    assert_eq!(
        (report.first_send_us, report.first_sends),
        (u64::MAX, first_sends)
    );
    assert_eq!(report.gets_per_datagram, [4, 1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.get_retries, 0);
}

/// A call that fails after an earlier call of the same poll took a datagram loses the datagram it leads and no other.
/// With 17 GETs due as datagrams of 8, 8 and 1 and a transport that takes one datagram per call, the first call takes
/// the first eight, the second call fails and loses the middle eight, and the third call sends the last GET. The lost
/// eight move no counter and stay sent until their retries, which give them their first sends.
#[test]
fn a_call_that_fails_after_a_taken_one_loses_the_datagram_it_leads() {
    let (pool, releases) = (wide_pool(), wide_releases());
    let mut owner = Owner::wide(vec![]);
    let (mut client, limits, _owner_end, net, turn) =
        throttled(&pool, &releases, Box::default(), &mut owner, 34);
    let now = turn * 100;
    gets(&mut client, 17, now);
    limits.offered.borrow_mut().clear();
    limits.per_call.set(1);
    limits.fail_after.set(Some(1));
    let report = client.poll(now);
    assert_eq!(
        (report.sent, report.blocked, report.failed),
        (2, false, Some(Some(libc::EIO)))
    );
    assert_eq!(
        *limits.offered.borrow(),
        [vec![1536, 1536, 192], vec![1536, 192], vec![192]]
    );
    let first: Vec<_> = (0..8u64).map(|n| (Kind::Get, n << 48 | n, 1 + n)).collect();
    assert_eq!(
        sent(&net),
        [(1536, first), (192, vec![(Kind::Get, 16 << 48 | 16, 17)])]
    );
    assert_eq!(
        counters(&client),
        ([1, 0, 0, 0, 0, 0, 0, 1], 0, buckets(&[(0, 9)])),
        "the lost datagram of eight moves no counter"
    );
    limits.per_call.set(usize::MAX);
    assert_eq!(client.poll(now).sent, 0, "none of the lost eight is due");
    let report = client.poll(now + WIDE.fetch.retry_us);
    assert_eq!((report.sent, report.blocked), (3, false));
    assert_eq!(client.fetch_report().get_retries, 17);
    assert_eq!(
        counters(&client),
        (
            [2, 0, 0, 0, 0, 0, 0, 3],
            24_000,
            buckets(&[(0, 9), (11, 8)])
        ),
        "the lost eight take their first sends when their retries are taken"
    );
}

/// A poll whose frames are one datagram of fetch frames makes one transport call for that datagram, and the call's
/// result moves what a call for the same datagram moves in a longer poll. A lone GET the transport refuses stays
/// due: the poll reports `(sent, blocked)` of (0, true), no counter moves, and the next poll offers the datagram
/// again; once taken 400 µs after admission it counts one datagram of one GET and one first send in the bucket
/// that starts at 256 µs. A lone ACK the transport refuses stays due as well and moves no GET counter when it is
/// taken. A lone GET whose call fails is lost as sent: the poll reports the failure, the next poll makes no call and
/// no counter moves. A GET with a PUT BEGIN staged behind it is two datagrams, which leave in one call.
#[test]
fn a_poll_of_one_fetch_datagram_makes_one_call_and_keeps_its_result() {
    let shared = crate::storage::owner_fixture::arena(4);
    let (pool, releases) = (wide_pool(), wide_releases());
    let mut owner = Owner::wide(vec![([1; 32], object(1_000, 41))]);
    let (mut client, limits, mut owner_end, net, turn) =
        throttled(&pool, &releases, four_sources(&shared), &mut owner, 41);
    let now = turn * 100;
    fn get<'m>(client: &mut Client<'m, Throttled<'m>>, now: u64) -> RequestId {
        client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap()
    }
    let unmoved = ([0; MAX_PACKED_GETS], 0, [0; FIRST_SEND_BUCKETS]);

    let refused = get(&mut client, now);
    limits.allowance.set(Some(0));
    limits.offered.borrow_mut().clear();
    let report = client.poll(now);
    assert_eq!(
        (report.sent, report.blocked, report.failed),
        (0, true, None)
    );
    assert_eq!(
        counters(&client),
        unmoved,
        "a refused lone GET moves nothing"
    );
    limits.allowance.set(None);
    let report = client.poll(now + 400);
    assert_eq!((report.sent, report.blocked), (1, false));
    assert_eq!(
        *limits.offered.borrow(),
        [vec![HEADER_LEN], vec![HEADER_LEN]],
        "each poll made one call for the lone GET"
    );
    let mut gets_per_datagram = [0; MAX_PACKED_GETS];
    gets_per_datagram[0] = 1;
    let taken_once = (gets_per_datagram, 400, buckets(&[(8, 1)]));
    assert_eq!(counters(&client), taken_once);

    run_between(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        (now + 500, now + 900),
        false,
        &[],
    );
    limits.allowance.set(Some(0));
    limits.offered.borrow_mut().clear();
    let report = client.poll(now + 1_000);
    assert!(report.received > 0, "premise: the fragment arrived");
    assert_eq!(
        (report.sent, report.blocked),
        (0, false),
        "the final ACK waits one gap wait in the kept record"
    );
    let report = client.poll(now + 1_500);
    assert_eq!((report.sent, report.blocked), (0, true));
    limits.allowance.set(None);
    assert!(in_flight(&net).is_empty(), "premise: the link is empty");
    assert_eq!(client.poll(now + 1_600).sent, 1);
    assert_eq!(
        *limits.offered.borrow(),
        [vec![HEADER_LEN], vec![HEADER_LEN]],
        "each poll made one call for the lone ACK"
    );
    let ack = in_flight(&net);
    assert_eq!(ack.len(), 1, "the refused ACK left in the next poll");
    assert_eq!(
        (ack[0].0, ack[0].1[0].0),
        (HEADER_LEN, Kind::Ack),
        "premise: the lone frame is an ACK"
    );
    assert_eq!(
        counters(&client),
        taken_once,
        "a lone ACK moves no GET counter"
    );
    settle(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        (now + 1_700, now + 1_900),
        &[refused],
    );

    let _lost = get(&mut client, now + 2_000);
    limits.offered.borrow_mut().clear();
    limits.fail_next.set(true);
    let report = client.poll(now + 2_000);
    assert_eq!(
        (report.sent, report.blocked, report.failed),
        (0, false, Some(Some(libc::EIO)))
    );
    assert!(now + 2_100 < now + 2_000 + WIDE.fetch.retry_us);
    assert_eq!(client.poll(now + 2_100).sent, 0);
    assert_eq!(
        *limits.offered.borrow(),
        [vec![HEADER_LEN]],
        "the failed call carried the GET alone, and the next poll made no call"
    );
    assert_eq!(
        counters(&client),
        taken_once,
        "a lone GET whose call fails moves nothing"
    );

    let _beside = get(&mut client, now + 2_200);
    client
        .put([7; 32], CacheVersion(0), now + 2_200, 1_000_000)
        .unwrap();
    limits.offered.borrow_mut().clear();
    assert_eq!(client.poll(now + 2_200).sent, 2);
    assert_eq!(
        *limits.offered.borrow(),
        [vec![HEADER_LEN, HEADER_LEN]],
        "a GET and a PUT BEGIN leave in one call of two datagrams"
    );
    gets_per_datagram[0] = 2;
    assert_eq!(
        counters(&client),
        (gets_per_datagram, 400, buckets(&[(0, 1), (8, 1)]))
    );
}

/// The hosted order over the loan: the frames that no call carried leave once, behind the recovery half, and behind a
/// closed admission they are offered by the close alone. The client's transport is the hosted runtime's loan over an
/// end whose reclaim comes in two halves, as the port's burst's does: each poll's ask makes the cleanup half, and
/// the case makes the recovery half behind the poll, with the body's word on admission, as the runtime's loop does
/// behind a turn. Twenty GETs leave and are cancelled, and the end's recovery is due at the first call of the poll
/// that stages their CANCELs: the call carries eight and loses them, twelve stay due, and the client names an
/// immediate wake. The poll's ask made the cleanup half and ran no recovery.
///
/// - Admission open: the recovery half behind the turn runs the recovery, and the next poll offers the twelve, in two
///   calls that the end takes. The poll behind it makes no call.
/// - Admission closed: the recovery half begins no recovery, and no poll follows. The client's next act is its close,
///   which makes one call, of eight of the twelve: the end refuses it, the close ends there, and its report holds the
///   failure with `blocked`, since four CANCELs are left that no call carried. No CANCEL of the twelve left.
///
/// The case rejects a loan whose poll-time reclaim recovers, a client that offers ahead of the recovery half, which
/// the end refuses again, and a close that goes on behind the refusal.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[test]
fn the_frames_that_no_call_carried_leave_behind_the_loan_s_recovery_half_and_at_a_closed_admission_by_the_close()
 {
    use crate::native::hosted::OnLoan;
    let eio = Some(Some(libc::EIO));
    for closed in [false, true] {
        let (pool, releases) = (wide_pool(), wide_releases());
        let mut owner = Owner::wide(vec![]);
        let (client_end, mut owner_end, net) = network(64, 8400, 46, [Faults::default(); 2]);
        let (mut transport, limits) = Throttled::new(client_end);
        let loan = OnLoan::new(&mut transport).halved(Throttled::returns, Throttled::recovery);
        let mut client = wide_client(&pool, &releases, &loan, Box::default());
        client.session(0);
        let mut turn = 0;
        while client.state() != SessionState::Active {
            assert!(turn < 1_000, "premise: the session opens");
            round(&mut [
                Act::new(Actor::Link(0), &mut || net.borrow_mut().advance(turn)),
                Act::new(Actor::Client(0), &mut || {
                    let _ = client.poll(turn * 100);
                    loan.reclaim_owed(|| false);
                }),
                Act::new(Actor::Double(0), &mut || {
                    owner.turn(&mut owner_end, turn * 100)
                }),
            ]);
            turn += 1;
        }
        take_toward(&net, 1);
        let now = turn * 100;
        let ids = gets(&mut client, 20, now);
        assert_eq!(client.poll(now).sent, 3, "premise: the twenty GETs left");
        loan.reclaim_owed(|| false);
        take_toward(&net, 1);
        for id in &ids {
            client.cancel(*id);
        }
        limits.offered.borrow_mut().clear();
        limits.halves.borrow_mut().clear();
        limits.due_after.set(Some(0));
        // The turn whose poll is refused.
        let report = client.poll(now);
        assert_eq!(
            (report.sent, report.failed, client.next_deadline_us()),
            (0, eio, Some(0)),
            "closed: {closed}: the refused poll, and the wake for the twelve CANCELs that no call carried"
        );
        assert_eq!(
            (&*limits.offered.borrow(), &*limits.halves.borrow()),
            (&vec![vec![HEADER_LEN; 8]], &vec![(1, Half::Cleanup)]),
            "closed: {closed}: the poll's ask made the cleanup half behind its one call, and no recovery"
        );
        // Behind the turn: the recovery half, with the body's word on admission.
        loan.reclaim_owed(|| closed);
        if closed {
            let (report, _loan) = client.close(now);
            assert_eq!(
                (report.sent, report.blocked, report.failed),
                (0, true, eio),
                "the close ends at the refusal, and four CANCELs are left that no call carried"
            );
            assert_eq!(
                (&*limits.offered.borrow(), &*limits.halves.borrow()),
                (
                    &vec![vec![HEADER_LEN; 8]; 2],
                    &vec![(1, Half::Cleanup), (1, Half::HeldBack)]
                ),
                "the recovery half began no recovery, and the close made one call"
            );
            assert!(take_toward(&net, 1).is_empty(), "no CANCEL left");
            continue;
        }
        let report = client.poll(now);
        loan.reclaim_owed(|| false);
        assert_eq!(
            (report.sent, report.blocked, report.failed),
            (12, false, None),
            "the next turn's poll sends the twelve"
        );
        assert_eq!(
            (&*limits.offered.borrow(), &*limits.halves.borrow()),
            (
                &vec![
                    vec![HEADER_LEN; 8],
                    vec![HEADER_LEN; 8],
                    vec![HEADER_LEN; 4]
                ],
                &vec![(1, Half::Cleanup), (1, Half::Recovery), (3, Half::Cleanup)]
            ),
            "the recovery half stands between the refused call and the two calls that carry the twelve"
        );
        let refused = limits.refused.borrow();
        let lost = (refused.iter().flatten()).map(|frame| kind_request_sequence(frame).1);
        let left = sent(&net).into_iter().flat_map(|(_, frames)| frames);
        let mut requests: Vec<u64> = lost.chain(left.map(|(_, request, _)| request)).collect();
        requests.sort_unstable();
        assert_eq!(
            requests,
            (0..20u64).map(|n| n << 48 | n).collect::<Vec<_>>(),
            "each CANCEL was lost in the refused call or left once"
        );
        assert_eq!(
            client.poll(now).sent,
            0,
            "and the poll behind it has none due"
        );
        assert_eq!(limits.offered.borrow().len(), 3, "so it makes no call");
    }
}
