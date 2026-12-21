//! The data round's order over size classes: a request that can finish within one visit sends ahead of a longer one, and the requests of one class take turns of [`DATA_BURST`] frames while shorter requests interrupt them.

use crate::storage::EngineBudget;

use super::datagram::PeerId;
use super::frame::Kind;
use super::pace::Shaper;
use super::requests::RequestTable;
use super::serve::{DATA_BURST, GetOutcome, Manifest, ServeConfig};
use super::serve_tests::{CONFIG, Core, get, payload};
use super::served::Request;
use super::session::{Admitted, Caps};

type Chunk = Box<[u8]>;

/// Wire slots of each peer, and the receive window every GET is granted in full.
const SLOTS: u32 = 48;
const WINDOW: u32 = 64;

fn core(peers: u16) -> Core<Chunk> {
    let config = ServeConfig {
        slots: SLOTS,
        ..CONFIG
    };
    let table = RequestTable::<Request<Chunk>>::new(64, peers, SLOTS);
    Core::new(
        config,
        table,
        peers,
        128,
        0,
        4,
        &mut EngineBudget::new(1 << 22),
    )
    .unwrap()
}

/// Admits a GET of `peer` on wire slot `slot` and delivers its whole object of `fragments` full fragments.
fn serve(core: &mut Core<Chunk>, peer: u16, slot: u16, fragments: u32, now_us: u64) {
    let admitted = Admitted {
        peer: PeerId(peer),
        epoch: 4,
        caps: Caps {
            slots: SLOTS,
            window: WINDOW,
        },
    };
    let GetOutcome::Read { id, .. } = core.get(admitted, &get(slot, 0, WINDOW), now_us) else {
        panic!("a new request");
    };
    core.read_started(id);
    let body = fragments as usize * 8192;
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: body as u32,
    };
    assert!(core.chunk(
        id,
        manifest,
        0..body as u64,
        payload(body).into(),
        &[],
        now_us
    ));
}

/// A request whose two fragments fit one visit sends its START and both fragments before a request of forty fragments sends any frame, whichever of the two was admitted first and so holds the lower table slot. A round that visits ready requests in table-slot order alone sends the long request's first visit ahead in one of the two orders.
#[test]
fn a_request_one_visit_from_its_end_sends_ahead_of_a_longer_request() {
    for long_first in [true, false] {
        let mut core = core(2);
        let (long, short) = (PeerId(0), PeerId(1));
        if long_first {
            serve(&mut core, long.0, 1, 40, 0);
            serve(&mut core, short.0, 1, 2, 0);
        } else {
            serve(&mut core, short.0, 1, 2, 0);
            serve(&mut core, long.0, 1, 40, 0);
        }
        core.check_indexes();
        let mut sent = Vec::new();
        core.poll(0, 12, |frames| {
            frames
                .map(|out| sent.push((out.peer, out.header.kind, out.header.index)))
                .count()
        });
        core.check_indexes();
        let mut expected = vec![
            (short, Kind::Start, 0),
            (short, Kind::Data, 0),
            (short, Kind::Data, 1),
            (long, Kind::Start, 0),
        ];
        expected.extend((0..8).map(|index| (long, Kind::Data, index)));
        assert_eq!(sent, expected, "long admitted first: {long_first}");
    }
}

/// Two requests of sixty-four fragments each, with no receipt, stay in one class and alternate visits of [`DATA_BURST`] frames under a shaper that admits about one frame a poll, while a one-fragment request arrives every fourth poll and sends ahead of them. Each long request's visit spans several polls and several of those arrivals, so a round that kept one open burst for every class, which a throttled short request's visit then replaces, restarts the interrupted visit's count and sends runs longer than [`DATA_BURST`].
#[test]
fn requests_of_one_class_take_turns_while_shorter_requests_interrupt_them() {
    let mut core = core(3);
    core.control(0, Some(0));
    core.control(Shaper::CONTROL_US, Some(1));
    assert_eq!(core.report().shaped_bytes_per_s, Shaper::FLOOR);
    let start = Shaper::CONTROL_US;
    serve(&mut core, 0, 1, 64, start);
    serve(&mut core, 1, 1, 64, start);
    // Each long request sends its START and sixty-four fragments.
    let frames_each = 65;
    let mut order: Vec<u16> = Vec::new();
    let mut shorts = Vec::new();
    let (mut polls, mut arrived) = (0u64, 0u16);
    while order.len() < 2 * frames_each {
        assert!(polls < 4_000, "the long requests finish");
        let now = start + polls * 20;
        if polls % 4 == 0 && u32::from(arrived) < SLOTS {
            serve(&mut core, 2, arrived, 1, now);
            arrived += 1;
        }
        core.poll(now, 64, |frames| {
            frames
                .map(|out| match out.peer.0 {
                    2 => shorts.push((polls, out.header.kind)),
                    peer => order.push(peer),
                })
                .count()
        });
        core.check_indexes();
        polls += 1;
    }
    let first = order[0];
    let mut expected = Vec::new();
    for _ in 0..frames_each / DATA_BURST {
        expected.extend([first; DATA_BURST]);
        expected.extend([1 - first; DATA_BURST]);
    }
    expected.extend([first, 1 - first]);
    assert_eq!(order, expected);
    // The arrivals did interrupt: more than one long visit's worth of them sent while the long requests ran.
    assert!(
        shorts.len() > 2 * DATA_BURST,
        "{} short frames",
        shorts.len()
    );
}
