//! The data round's order of visits, [`DataOrder`]: under `FewestLeft` the ready request with the fewest
//! fragments left to send for the first time goes first, the cursor's request gets one visit behind each
//! [`TURN_GAP`] frames of such visits, and a batch that a sender or the shaper cuts short continues in the
//! order of a whole one; and a first send behind a wait that no receipt was owed restarts the request's
//! retry clock. Under `Turn`, the order a core is built with, each ready request gets one visit in
//! table-slot order.
//!
//! Each test drives a real `ServeCore`, composed as the owner composes it (`serve_tests::Core`), with GETs
//! of two peers. Every object is retained whole and granted whole, no ACK arrives outside the last test,
//! each pacer holds a token for every frame, and the shaper is unshaped except in the test that names it,
//! so the order alone decides which
//! frame a poll stages next. A request's frames are its START and then its DATA fragments in index order,
//! at most [`DATA_BURST`] frames a visit; under `FewestLeft` a due START makes its request a pick, in a visit
//! of its own.
//!
//! Every expected sequence is worked by hand from the rule in `DataOrder`'s documentation. The two tests
//! of a cut batch hold the cut runs to the whole run's sequence, which
//! `the_cursors_request_gets_one_visit_behind_each_gap_of_fewest_left_frames` pins frame by frame.

use crate::storage::EngineBudget;

use super::datagram::PeerId;
use super::frame::Kind;
use super::pace::{Pacer, Shaper};
use super::requests::{RequestId, RequestTable};
use super::serve::{DATA_BURST, DataOrder, GetOutcome, Manifest, ServeConfig, TURN_GAP};
use super::serve_tests::{CONFIG, Core, ack, get, payload, session};
use super::served::Request;
use super::session::Admitted;

type Chunk = Box<[u8]>;

/// One staged frame: its peer, kind and fragment index.
type Frame = (u16, Kind, u32);

/// Bytes of one fragment.
const FRAGMENT: usize = 8192;
/// The most frames one poll of these tests stages: the core's batch.
const BATCH: usize = 128;

/// A core for two peers with a batch of [`BATCH`] frames, visiting in `order`.
fn core(order: DataOrder) -> Core<Chunk> {
    core_of(CONFIG, order)
}

/// A core of `config` for two peers with a batch of [`BATCH`] frames, visiting in `order`.
fn core_of(config: ServeConfig, order: DataOrder) -> Core<Chunk> {
    let table = RequestTable::<Request<Chunk>>::new(4, 2, 2);
    let mut core = Core::new(
        config,
        table,
        2,
        BATCH as u32,
        0,
        4,
        &mut EngineBudget::new(1 << 20),
    )
    .expect("a funded core");
    core.serve.set_data_order(order);
    core
}

/// The manifest of `peer`'s object of `fragments` whole fragments.
fn manifest(peer: u16, fragments: u32) -> Manifest {
    Manifest {
        allocation: 7 + u64::from(peer),
        metadata_len: 0,
        body_len: fragments * FRAGMENT as u32,
    }
}

/// Admits a GET of `peer` for an object of `fragments` whole fragments, retained whole and granted whole.
fn request(core: &mut Core<Chunk>, peer: u16, fragments: u32) -> RequestId {
    request_on(core, peer, 1, fragments, fragments)
}

/// Admits a GET of `peer` on its wire slot `wire` for an object of `fragments` whole fragments, retained
/// whole, of which the client grants the first `grant`.
fn request_on(
    core: &mut Core<Chunk>,
    peer: u16,
    wire: u16,
    fragments: u32,
    grant: u32,
) -> RequestId {
    let admitted = Admitted {
        peer: PeerId(peer),
        ..session(fragments)
    };
    let GetOutcome::Read { id, .. } = core.get(admitted, &get(wire, 0, grant), 0) else {
        panic!("a new request");
    };
    core.read_started(id);
    let body = fragments as usize * FRAGMENT;
    let manifest = manifest(peer, fragments);
    assert!(core.chunk(id, manifest, 0..body as u64, payload(body).into(), &[], 0));
    id
}

/// One poll at `now_us` with room for `budget` frames whose sender takes the first `take` frames it is
/// offered; returns the frames taken.
fn poll(core: &mut Core<Chunk>, now_us: u64, budget: usize, take: usize) -> Vec<Frame> {
    let mut sent = Vec::new();
    core.poll(now_us, budget, |frames| {
        for out in frames.take(take) {
            sent.push((out.peer.0, out.header.kind, out.header.index));
        }
        sent.len()
    });
    core.check_indexes();
    sent
}

fn start(peer: u16) -> Frame {
    (peer, Kind::Start, 0)
}

fn data(peer: u16, indexes: std::ops::Range<u32>) -> impl Iterator<Item = Frame> {
    indexes.map(move |index| (peer, Kind::Data, index))
}

/// Peer 0's object of 100 fragments in the lower table slot and peer 1's of 70 in the higher, under the
/// fewest-left order.
fn long_and_shorter() -> Core<Chunk> {
    let mut core = core(DataOrder::FewestLeft);
    let long = request(&mut core, 0, 100);
    let shorter = request(&mut core, 1, 70);
    assert!(
        long.slot() < shorter.slot(),
        "the cursor reaches the long request first"
    );
    core
}

/// The first [`BATCH`] frames [`long_and_shorter`] sends. Each due START goes first, in table-slot order.
/// Peer 1's request has fewer fragments left, so 56 of its fragments follow, seven visits of eight frames,
/// which with the two STARTs pass [`TURN_GAP`] frames. The cursor's visit follows, peer 0's first eight
/// fragments. Peer 1's last 14 fragments follow, and then peer 0's alone.
fn whole() -> Vec<Frame> {
    let mut frames = vec![start(0), start(1)];
    frames.extend(data(1, 0..56));
    frames.extend(data(0, 0..8));
    frames.extend(data(1, 56..70));
    frames.extend(data(0, 8..56));
    frames
}

/// The request with fewer fragments left sends every fragment it has before the other sends one, though
/// the other holds the lower table slot. An order that ignores the setting sends the other's first seven
/// fragments first, as the control shows.
#[test]
fn the_fewest_left_order_sends_the_request_with_fewer_fragments_left_whole_first() {
    let mut core = core(DataOrder::FewestLeft);
    let long = request(&mut core, 0, 20);
    let short = request(&mut core, 1, 3);
    assert!(long.slot() < short.slot());
    let sent = poll(&mut core, 0, 64, 64);
    let mut expected = vec![start(0), start(1)];
    expected.extend(data(1, 0..3));
    expected.extend(data(0, 0..20));
    assert_eq!(sent, expected);
}

/// The control: a core left at the order it is built with visits the same two requests in table-slot
/// order, eight frames a visit.
#[test]
fn the_turn_order_gives_each_ready_request_eight_frames_in_slot_order() {
    let mut core = core(DataOrder::default());
    let long = request(&mut core, 0, 20);
    let short = request(&mut core, 1, 3);
    assert!(long.slot() < short.slot());
    let sent = poll(&mut core, 0, 64, 64);
    let mut expected = vec![start(0)];
    expected.extend(data(0, 0..7));
    expected.push(start(1));
    expected.extend(data(1, 0..3));
    expected.extend(data(0, 7..20));
    assert_eq!(sent, expected);
}

/// The order reads the fragments a request has left, not its object's length: behind the new request's
/// START, an object of 12 fragments with 4 left goes ahead of a whole object of 6. An order by object
/// length sends the object of 6 first.
#[test]
fn the_fewest_left_order_counts_the_fragments_left_and_not_the_objects_length() {
    let mut core = core(DataOrder::FewestLeft);
    request(&mut core, 0, 12);
    let mut first = vec![start(0)];
    first.extend(data(0, 0..8));
    assert_eq!(poll(&mut core, 0, 9, 9), first);
    request(&mut core, 1, 6);
    let mut expected = vec![start(1)];
    expected.extend(data(0, 8..12));
    expected.extend(data(1, 0..6));
    assert_eq!(poll(&mut core, 0, 64, 64), expected);
}

/// Behind [`TURN_GAP`] frames of fewest-left visits the cursor's request gets one visit of [`DATA_BURST`]
/// frames, so the request with the most fragments left still sends. An order with no such visit sends peer
/// 1's 70 fragments before peer 0's first.
#[test]
fn the_cursors_request_gets_one_visit_behind_each_gap_of_fewest_left_frames() {
    let mut core = long_and_shorter();
    let sent = poll(&mut core, 0, BATCH, BATCH);
    assert_eq!(sent, whole());
    // The two STARTs and seven visits of eight fragments are the first count at or past the gap.
    let gap = 2 + 7 * DATA_BURST;
    assert!(gap >= TURN_GAP as usize && gap - DATA_BURST < TURN_GAP as usize);
    assert!(sent[2..gap].iter().all(|frame| frame.0 == 1));
    assert!(sent[gap..gap + DATA_BURST].iter().all(|frame| frame.0 == 0));
}

/// A sender that takes a prefix of a batch leaves the core where an uncut batch would stand behind that
/// prefix: the frames of the cut poll and of the next one are the whole run's, for a cut at each START,
/// ahead of, at, inside and behind the cursor's visit and inside a fewest-left visit. A settle that gave
/// the cursor's visit no turn back, or left the count of fewest-left frames as the unsent frames raised it,
/// moves the cursor's visit in the second poll.
#[test]
fn a_batch_cut_short_by_its_sender_continues_in_the_order_of_a_whole_one() {
    for cut in [
        1, 2, 3, 9, 10, 11, 57, 58, 59, 62, 65, 66, 67, 79, 80, 100, 127,
    ] {
        let mut core = long_and_shorter();
        let mut sent = poll(&mut core, 0, BATCH, cut);
        assert_eq!(sent.len(), cut);
        sent.extend(poll(&mut core, 0, BATCH, BATCH));
        assert_eq!(sent[..BATCH], whole(), "cut behind frame {cut}");
    }
}

/// A shaper at its floor rate admits about fifteen fragments from a full bucket and six more each 100
/// microseconds, so it throttles every poll inside some visit; the frames the polls send are still the
/// whole run's, in its order.
#[test]
fn a_round_the_shaper_throttles_continues_in_the_order_of_an_unshaped_one() {
    let mut core = long_and_shorter();
    // A count that rose over an idle interval shapes the core at the floor and fills the bucket.
    core.control(0, Some(0));
    core.control(Shaper::CONTROL_US, Some(1));
    assert_eq!(core.report().shaped_bytes_per_s, Shaper::FLOOR);
    let mut sent = Vec::new();
    let mut polls = 0;
    while sent.len() < BATCH {
        let now_us = Shaper::CONTROL_US + polls * 100;
        let frames = poll(&mut core, now_us, 64, 64);
        assert!(
            frames.len() < 64,
            "the shaper, not the budget, ends each poll"
        );
        sent.extend(frames);
        polls += 1;
        assert!(polls < 1_000, "the polls send the batch");
    }
    assert!(polls > 8, "the shaper spread the batch over the polls");
    assert_eq!(sent[..BATCH], whole());
}

/// Under the fewest-left order a request can stand ready, every sent fragment acknowledged, for longer
/// than its retry interval of 1,000 microseconds, so the wait on a fragment's receipt counts from the
/// fragment's send. Fragments sent at 5,000 with the last receipt at 100 retry at 6,000 and not at the
/// tick that follows their send; a clock left at the last receipt counts a retry at 5,500.
#[test]
fn a_first_send_behind_an_acknowledged_wait_restarts_the_retry_clock() {
    let mut core = core(DataOrder::FewestLeft);
    request(&mut core, 0, 20);
    let mut first = vec![start(0)];
    first.extend(data(0, 0..8));
    assert_eq!(poll(&mut core, 0, 9, 9), first);
    // The client acknowledges the eight fragments at 100 microseconds.
    core.ack(
        session(20),
        &ack(&get(1, 0, 20), &manifest(0, 20), 8, 20),
        100,
    );
    // The request stands past 100 + 1,000 with nothing unacknowledged, which is no retry.
    core.tick(5_000);
    assert_eq!(core.report().retries, 0);
    assert_eq!(
        poll(&mut core, 5_000, 8, 8),
        data(0, 8..16).collect::<Vec<_>>()
    );
    core.tick(5_500);
    assert_eq!(core.report().retries, 0);
    core.tick(6_000);
    assert_eq!(core.report().retries, 1);
}

/// [`Pacer::admits`] answers as `ready` does and refills nothing: a bucket of two tokens that refills
/// 1,000 a second, emptied at 0, holds its next token from 1,000 microseconds on.
#[test]
fn a_pacer_admits_exactly_when_it_is_ready() {
    let mut pacer = Pacer::new(1_000, 2, 0);
    assert!(pacer.admits(0));
    assert!(pacer.take(0) && pacer.take(0));
    for now_us in [0, 1, 999, 1_000, 1_001, 5_000] {
        let mut refilled = pacer;
        assert_eq!(pacer.admits(now_us), refilled.ready(now_us), "at {now_us}");
        assert_eq!(pacer.admits(now_us), now_us >= 1_000, "at {now_us}");
    }
}

/// The fewest-left pick passes over a request whose peer's pacer holds no token and takes it again once
/// the pacer refilled. A bucket of five tokens that refills one a second carries the START and four
/// fragments at 0 and two fragments two seconds later; a pick that read the bucket as the last send left
/// it sends nothing then.
#[test]
fn the_fewest_left_pick_takes_a_request_again_once_its_peers_pacer_refilled() {
    let config = ServeConfig {
        rate_per_sec: 1,
        burst: 5,
        ..CONFIG
    };
    let mut core = core_of(config, DataOrder::FewestLeft);
    request(&mut core, 1, 6);
    let mut first = vec![start(1)];
    first.extend(data(1, 0..4));
    assert_eq!(poll(&mut core, 0, 64, 64), first);
    assert_eq!(poll(&mut core, 1_000, 64, 64), Vec::new());
    assert_eq!(
        poll(&mut core, 2_000_000, 64, 64),
        data(1, 4..6).collect::<Vec<_>>()
    );
}

/// A cursor's visit that finds nothing to send passes the turn to the next ready request. Peer 0's first
/// request, in the lowest slot, has its START sent and no fragment granted, so it stands ready with nothing
/// to send; peer 0's second request, of 90 fragments, holds the next slot, and peer 1's, of 70, the third.
/// Behind the three STARTs and 56 of peer 1's fragments the cursor's visit is due: it clears the first
/// request's ready bit, and the second request sends its first eight fragments ahead of peer 1's last 14.
/// A visit that spent the turn on the first request sends all of peer 1's fragments first.
#[test]
fn a_cursors_visit_with_nothing_to_send_passes_the_turn_on() {
    let mut core = core(DataOrder::FewestLeft);
    let waiting = request_on(&mut core, 0, 1, 100, 0);
    let long = request_on(&mut core, 0, 2, 90, 90);
    let shorter = request_on(&mut core, 1, 1, 70, 70);
    assert!(waiting.slot() < long.slot() && long.slot() < shorter.slot());
    let mut expected = vec![start(0), start(0), start(1)];
    expected.extend(data(1, 0..56));
    expected.extend(data(0, 0..8));
    expected.extend(data(1, 56..70));
    expected.extend(data(0, 8..55));
    assert_eq!(poll(&mut core, 0, BATCH, BATCH), expected);
}
