super::binding::head_form! {
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::ahead::{Ahead, Put, Step};
use super::loads::{self, Answer, Bound, End, Pace, Peer as _, Planned, Stated, Told};
use super::loads_tests::BEGIN;
use super::memory::{Far, Memory, Port, Rings};
use super::ops::{Class, Compare, Op};
use super::peer::{
    self, ASK_AGAIN_US, Board, Form, GETS, LARGE as LARGE_PUTS, LaidLines, Peer, Phase, Prepares,
    Setup, TTL_MS, UNSENT, Watch, Wire,
};
use super::shipped::Seats;
use crate::net::owner_tests::{OWNER, PRINCIPALS, entries, packet_arena};
use crate::net::put_tests::fenced_coverage;
use crate::net::{
    Bundle, DatagramError, Datagrams, DropReason, FRAGMENT_LEN, HEADER_LEN, Header, KIND_AT, Keys,
    Kind, Outgoing, Owner, PacketLease, PacketPool, Received, Status, parse,
};
use crate::storage::owner_fixture::{Device, SimControl, SimDisk, TestPlatform, arena, storage};
use crate::storage::store::Client as StoreClient;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store_tests::seeded_under;
use crate::storage::{CpuSet, Crc32c, EngineBudget, PoolKind};

const PATIENCE: Duration = Duration::from_secs(300);
const CLASSES: [Class; 2] = [
    Class {
        metadata: 10,
        body: 20_000,
    },
    Class {
        metadata: 0,
        body: 900,
    },
];
const LARGE: u32 = 20_010;
const SMALL: u32 = 900;

struct Scene<'p, 's, 'a, 'm> {
    owner: Owner<'s, 'a, 'm, TestPlatform, SimDisk, Tapped<'a>>,
    control: SimControl,
    coverage: Option<StoreClient<Shared, MemLog>>,
    peer: Peer<'p>,
    rings: Arc<Rings>,
    seen: Rc<RefCell<Vec<(Header, u32)>>>,
    parts: Rc<RefCell<Vec<Part>>>,
    loses: Rc<Cell<(u8, u32, u32)>>,
}

/// A DATA fragment that the owner's end of the rings took.
struct Part {
    header: Header,
    /// Whether the body gives the checksum that its header states.
    sound: bool,
    /// The owner's turn and the receive call that took it.
    taken: (u64, u64),
}

impl Part {
    fn named(&self) -> ([u8; 16], u64, u32) {
        let Header {
            client_nonce,
            request,
            index,
            ..
        } = self.header;
        (client_nonce, request, index)
    }
}

/// The owner's end of the rings, which keeps the header and the body checksum of each frame the owner receives.
struct Tapped<'a> {
    inner: Memory<'a>,
    seen: Rc<RefCell<Vec<(Header, u32)>>>,
    parts: Rc<RefCell<Vec<Part>>>,
    /// The owner's turns and receive calls so far.
    taken: (u64, u64),
    /// Of the fill of this key, the DATA fragment of this index is lost to the owner as often as the last number says. A
    /// repeat that an earlier fill left in the ring is no fragment of that fill.
    loses: Rc<Cell<(u8, u32, u32)>>,
}

impl<'a> Datagrams<'a> for Tapped<'a> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        self.taken.1 += 1;
        let count = self.inner.receive(pool, into, meta)?;
        for lease in into[..count].iter().flatten() {
            let bytes = lease.bytes();
            let packed = bytes[KIND_AT] == Kind::Get as u8;
            for frame in bytes.chunks(if packed { HEADER_LEN } else { bytes.len() }) {
                let frame = parse(Crc32c::detect(), frame, false).expect("a canonical frame");
                (self.seen.borrow_mut()).push((frame.header(), frame.body_crc()));
            }
        }
        for lease in &mut into[..count] {
            let bytes = lease.as_ref().map(|lease| lease.bytes());
            let Some(frame) = bytes.and_then(|bytes| parse(Crc32c::detect(), bytes, false).ok())
            else {
                continue;
            };
            let header = frame.header();
            if header.kind != Kind::PutData {
                continue;
            }
            let sound = frame.check_body(Crc32c::detect()).is_ok();
            let (key, index, times) = self.loses.get();
            if (header.key[0], header.index) == (key, index) && times > 0 {
                self.loses.set((key, index, times - 1));
                *lease = None;
            } else {
                let taken = self.taken;
                (self.parts.borrow_mut()).push(Part {
                    header,
                    sound,
                    taken,
                });
            }
        }
        Ok(count)
    }

    fn rx_ring(&self) -> u32 {
        self.inner.rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        self.inner.rx_drawn()
    }

    /// The owner reclaims once, at the head of each turn.
    fn reclaim(&mut self) {
        self.taken.0 += 1;
        self.inner.reclaim();
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        self.inner.send(batch)
    }
}

impl Scene<'_, '_, '_, '_> {
    fn turn(&mut self) {
        let now_us = loads::clock().expect("the monotonic clock reads") / 1_000;
        self.control.tick(64);
        self.owner.poll(now_us);
        if let Some(client) = &mut self.coverage {
            (self.owner.cover_pending(client, &mut Vec::new(), now_us)).expect("the pages commit");
        }
    }

    fn turn_until(&mut self, mut done: impl FnMut(&mut Self) -> bool) {
        let begun = Instant::now();
        while !done(self) {
            self.turn();
            assert!(
                begun.elapsed() < PATIENCE,
                "the scene ends inside its patience: {:?}",
                self.owner.report()
            );
        }
    }

    fn answered(&mut self, sends: &[Planned]) -> Vec<Answer> {
        let begin = self.peer.offer(sends).expect("the peer takes the phase");
        let mut answers = Vec::new();
        self.turn_until(|scene| scene.peer.take(&mut answers).expect("the peer stands"));
        assert_eq!(answers.len(), sends.len(), "one answer a send");
        for (send, answer) in sends.iter().zip(&answers) {
            let ahead = (1..begin + send.at).contains(&answer.sent);
            assert!(!ahead, "a send ahead of its instant: {answer:?}");
        }
        answers
    }

    /// A peer offers a fill's frames again when the owner stands still past its retry, and the owner declines a frame it already holds. So each datagram the owner drops is a declined one, and there are at most as many as frames that came again.
    fn drops_repeats_alone(&self) {
        let report = self.owner.report();
        let seen = self.seen.borrow();
        let named = |(frame, _): &(Header, u32)| {
            (frame.client_nonce, frame.kind, frame.request, frame.index)
        };
        let again = (seen.iter().enumerate())
            .filter(|(at, frame)| seen[..*at].iter().any(|first| named(first) == named(frame)))
            .count() as u64;
        let declined = report.dropped_by[DropReason::Declined as usize];
        assert!(
            report.dropped == declined && declined <= again,
            "{:?} with {again} frames again",
            report.dropped_by
        );
    }
}

fn bodies() -> Vec<u8> {
    (0..u64::from(LARGE + SMALL))
        .map(|at| (at.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as u8)
        .collect()
}

fn send(op: Op, key: u8, class: u8) -> Planned {
    let mut bytes = [0; 32];
    bytes[0] = key;
    Planned {
        at: 0,
        class,
        op,
        key: bytes,
        body: [(0, LARGE), (u64::from(LARGE), SMALL)][usize::from(class)],
        compare: Compare::Whole,
        behind: false,
        laid: false,
    }
}

#[derive(Clone, Copy)]
struct Asked {
    rings: (u32, u32),
    fenced: bool,
    stranger: bool,
    form: Form,
    watched: bool,
    split: bool,
    lines: LaidLines,
    changes: bool,
    prepares: Prepares,
    ttl_ms: u32,
    /// `PutConfig::ahead` and `PutConfig::ahead_large` of the owner.
    ahead: (u32, u32),
    short: bool,
    step_ns: u64,
}

const PLAIN: Asked = Asked {
    rings: (16, 64),
    fenced: true,
    stranger: false,
    form: Form::Client,
    watched: false,
    split: false,
    lines: LaidLines::Cache,
    changes: false,
    prepares: Prepares::Authority,
    ttl_ms: TTL_MS,
    ahead: (0, 0),
    short: false,
    step_ns: 50_000,
};

const FINE: Asked = Asked {
    step_ns: 1_000,
    ..PLAIN
};

/// Runs `body` under each form of the peers, and under the laid one with a thread that hands its datagrams over.
fn each(asked: Asked, body: impl Fn(Scene<'_, '_, '_, '_>)) {
    for form in [Form::Client, Form::Laid, Form::Unlaid] {
        scene(Asked { form, ..asked }, &body);
    }
    let watched = Asked {
        form: Form::Laid,
        watched: true,
        ..asked
    };
    scene(watched, &body);
}

/// `Ground` holds the owner and the rings before `scene` starts the peer.
struct Ground<'s, 'a, 'm> {
    owner: Owner<'s, 'a, 'm, TestPlatform, SimDisk, Tapped<'a>>,
    control: SimControl,
    coverage: Option<StoreClient<Shared, MemLog>>,
    wire: Wire,
    rings: Arc<Rings>,
    seen: Rc<RefCell<Vec<(Header, u32)>>>,
    parts: Rc<RefCell<Vec<Part>>>,
    loses: Rc<Cell<(u8, u32, u32)>>,
}

fn scene<R>(asked: Asked, body: impl FnOnce(Scene<'_, '_, '_, '_>) -> R) -> R {
    let permitted = CpuSet::current().expect("the permitted processors");
    let cpus = permitted.cpus().take(if asked.split { 2 } else { 0 });
    let cpus: Vec<usize> = cpus.collect();
    let bodies = bodies();
    let permitted = CpuSet::current().expect("the thread's affinity reads");
    let processor = permitted.cpus().last().expect("a permitted processor");
    ground(asked, |ground| {
        std::thread::scope(|scope| {
            let _turns = loads::turns::begin(asked.step_ns);
            let setup = Setup {
                far: Far::over(Arc::clone(&ground.rings)),
                wire: ground.wire,
                bodies: &bodies,
                classes: &CLASSES,
                cpus,
                form: asked.form,
                watch: match asked.watched {
                    true => Watch::At(processor),
                    false => Watch::None,
                },
                lines: asked.lines,
                changes: asked.changes,
                prepares: asked.prepares,
                ttl_ms: asked.ttl_ms,
            };
            body(Scene {
                owner: ground.owner,
                control: ground.control,
                coverage: ground.coverage,
                peer: Peer::start(scope, setup).expect("the peer's thread starts"),
                rings: ground.rings,
                seen: ground.seen,
                parts: ground.parts,
                loses: ground.loses,
            })
        })
    })
}

fn ground<R>(asked: Asked, body: impl FnOnce(Ground<'_, '_, '_>) -> R) -> R {
    let (storage, buffers) = (storage(8), arena(8));
    let mut config = OWNER;
    (config.put.ahead, config.put.ahead_large) = asked.ahead;
    config.put.window = config.put.window.max(asked.ahead.1);
    config.caps.window = config.caps.window.max(asked.ahead.1);
    let data = (config.put.puts * config.put.window).max(24);
    let packets = packet_arena(asked.rings.0 + 24 + data, 16384);
    let receive = PacketPool::new(&packets, PoolKind::PacketReceive, asked.rings.0 + 24)
        .expect("a receive pool");
    let Device { volume, control } = Device::new(&storage, &buffers);
    let cache = storage.issue_cache().expect("the storage's cache");
    let registration = cache.register().expect("a registration");
    let bundle = Bundle {
        cache,
        registration,
        volume,
    };
    let keyed = entries();
    let keys = Keys {
        principals: &PRINCIPALS,
        entries: &keyed,
        epoch: 1,
        put: &PRINCIPALS,
    };
    let rings = Rings::new(asked.rings.0, asked.rings.1);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let parts = Rc::new(RefCell::new(Vec::new()));
    let loses = Rc::new(Cell::new((0, 0, 0)));
    let transport = Tapped {
        inner: Memory::over(Arc::clone(&rings)),
        seen: Rc::clone(&seen),
        parts: Rc::clone(&parts),
        taken: (0, 0),
        loses: Rc::clone(&loses),
    };
    let mut budget = EngineBudget::new(1 << 26);
    if asked.short {
        (
            config.caps.slots,
            config.peer_requests,
            config.request_slots,
        ) = (3, 3, 6);
    }
    let told = config;
    config.peer_put_reserve += 2 * u32::from(asked.short);
    let mut owner = Owner::start(config, bundle, keys, transport, &receive, &mut budget)
        .map_err(|refused| refused.error)
        .expect("the owner starts over the rings");
    let coverage = asked.fenced.then(|| {
        let store = seeded_under(owner.tenure());
        let (fencing, client) = fenced_coverage(&store, owner.tenure());
        owner
            .install_coverage(fencing)
            .expect("the coverage installs");
        client
    });
    let mut peers = [0, 1].map(|at| {
        let key: [u8; 32] = keyed[at].key.try_into().expect("a key of 32 bytes");
        (PRINCIPALS[at], key)
    });
    if asked.stranger {
        peers[1].1[0] ^= 1;
    }
    body(Ground {
        owner,
        control,
        coverage,
        wire: Wire {
            endpoint: OWNER.endpoint,
            peers,
            epoch: 1,
            config: told,
        },
        rings,
        seen,
        parts,
        loses,
    })
}

fn ready(scene: &mut Scene<'_, '_, '_, '_>) {
    scene.turn_until(|scene| scene.peer.ready().expect("the peer stands"));
}

#[test]
fn a_fill_a_hit_and_an_invalidate_cross_the_rings() {
    each(PLAIN, |mut scene| {
        ready(&mut scene);
        let fill = scene.answered(&[send(Op::Fill, 1, 0)])[0];
        assert_eq!(fill.end_kind, End::Stored);
        assert!(fill.sent > 0 && fill.first_data >= fill.sent && fill.end >= fill.first_data);
        let hit = scene.answered(&[send(Op::Get, 1, 0)])[0];
        assert_eq!(hit.end_kind, End::Hit);
        assert!(hit.sent >= fill.end && hit.end >= hit.sent);
        let gone = scene.answered(&[send(Op::Invalidate, 1, 0)])[0];
        assert_eq!(gone.end_kind, End::Stored);
        assert_eq!(
            scene.answered(&[send(Op::Get, 1, 0)])[0].end_kind,
            End::Miss
        );
        let report = scene.owner.report();
        scene.drops_repeats_alone();
        assert!(report.dropped <= u64::from(fill.again), "{report:?}");
        assert_eq!(scene.rings.moved(), report.received + report.sent);
    });
}

/// A client's share of 192 requests keeps 128 places for its PUTs, and its session opens 96 slots.
#[test]
fn a_session_of_fewer_slots_than_its_client_s_puts_still_asks_the_64_gets_the_owner_gives_it() {
    let mut config = OWNER;
    (config.peer_requests, config.peer_put_reserve) = (192, 128);
    let gets = |slots| {
        let mut config = config;
        config.caps.slots = slots;
        let wire = Wire {
            endpoint: OWNER.endpoint,
            peers: PRINCIPALS.map(|principal| (principal, [0; 32])),
            epoch: 1,
            config,
        };
        let (session, bounds) = wire.bounds();
        (session, bounds[GETS])
    };
    assert_eq!(
        [192, 96, 48].map(gets),
        [(192, 64), (96, 64), (48, 48)],
        "a session's slots, and the gets it asks at once"
    );
}

/// Two clients of an owner of 168 GETs hold 42 places each and 84 in common; of an owner of 8 they hold 2 each and 4 in common.
#[test]
fn a_peer_asks_its_part_of_the_common_gets_less_eight_and_of_few_all_of_it() {
    let asked = |(own, common): (u32, u32)| {
        let mut config = OWNER;
        config.peer_requests = own + config.peer_put_reserve;
        config.common_gets = common;
        config.caps.slots = 512;
        let wire = Wire {
            endpoint: OWNER.endpoint,
            peers: PRINCIPALS.map(|principal| (principal, [0; 32])),
            epoch: 1,
            config,
        };
        wire.bounds().1[GETS]
    };
    assert_eq!(
        [(42, 84), (2, 4), (4, 8), (8, 0)].map(asked),
        [76, 4, 7, 8],
        "the gets that one of two peers asks at once"
    );
}

/// Rejects a thread for both clients of one of several owners that asks the common places as two threads do. It gives the clients' receipts by turns, so more ended gets still hold their places when it asks anew than each client leaves free.
#[test]
fn one_thread_for_both_clients_asks_the_places_of_each_alone_and_two_threads_ask_the_common_ones() {
    let mut config = OWNER;
    (config.peer_requests, config.peer_put_reserve) = (42 + 30, 30);
    (config.common_gets, config.caps.slots) = (84, 42 + 84 + 30);
    let wire = Wire {
        endpoint: OWNER.endpoint,
        peers: PRINCIPALS.map(|principal| (principal, [0; 32])),
        epoch: 1,
        config,
    };
    let gets = |peers: &[usize], watch| {
        let seats = Seats {
            peers: peers.to_vec(),
            watch,
            ..Seats::unplaced()
        };
        super::owners::asked_from(wire, &seats).bounds().1[GETS]
    };
    assert_eq!(gets(&[7], Watch::At(5)), 42);
    assert_eq!(gets(&[7, 5], Watch::Second), 42);
    assert_eq!(gets(&[7, 8], Watch::At(5)), 76);
    assert_eq!(gets(&[7, 5, 8], Watch::Second), 76);
}

#[test]
fn an_invalidate_the_owner_drops_is_unanswered_at_its_bound() {
    let asked = Asked {
        fenced: false,
        ..PLAIN
    };
    each(asked, |mut scene| {
        ready(&mut scene);
        let answer = scene.answered(&[send(Op::Invalidate, 1, 0)])[0];
        assert_eq!((answer.end_kind, answer.end), (End::Unanswered, 0));
        let dropped = scene.owner.report().dropped_by[DropReason::Declined as usize];
        assert_eq!(dropped, 1);
    });
}

#[test]
fn rings_of_one_buffer_and_one_datagram_hold_both_sides_back_and_lose_nothing() {
    for ahead in [(0, 0), (2, 0)] {
        let asked = Asked {
            rings: (2, 1),
            ahead,
            ..PLAIN
        };
        each(asked, |mut scene| {
            ready(&mut scene);
            for op in [Op::Fill, Op::Get] {
                let sends: Vec<_> = (1..=6).map(|key| send(op, key, key % 2)).collect();
                let ends: Vec<_> = (scene.answered(&sends).iter())
                    .map(|answer| answer.end_kind)
                    .collect();
                let end = if op == Op::Get { End::Hit } else { End::Stored };
                assert_eq!(ends, [end; 6], "{ahead:?}");
            }
            scene.drops_repeats_alone();
            assert_eq!(scene.owner.report().failed, 0, "{ahead:?}");
        });
    }
}

#[test]
fn frames_under_another_key_are_refused_as_unauthenticated_and_open_no_session() {
    let asked = Asked {
        stranger: true,
        ..PLAIN
    };
    each(asked, |mut scene| {
        let refused = DropReason::Unauthenticated as usize;
        scene.turn_until(|scene| {
            assert_eq!(scene.peer.ready(), Ok(false));
            scene.owner.report().dropped_by[refused] >= 2
        });
        let report = scene.owner.report();
        assert_eq!(report.dropped, report.dropped_by[refused]);
    });
}

#[test]
fn a_fill_behind_a_get_begins_behind_the_get_s_miss_and_is_left_out_behind_a_hit() {
    each(PLAIN, |mut scene| {
        ready(&mut scene);
        let laid: Vec<_> = (1..=16).map(|key| send(Op::Fill, key, 0)).collect();
        scene.answered(&laid);
        for at in [0, 1] {
            let gets = (1..=16).map(|key| Planned {
                at,
                ..send(Op::Get, key, 0)
            });
            let asked = |key| {
                let get = send(Op::Get, key, 1);
                let fill = Planned {
                    at,
                    behind: true,
                    ..send(Op::Fill, key, 1)
                };
                [Planned { at, ..get }, fill]
            };
            // On a loaded host the record of an earlier request can still stand, and the owner refuses a fill beside it.
            let pressed = End::Refused(Status::RequestPressure as u8);
            let first = 64 * (1 + at as u8);
            let new = (first..first + 32).find(|&new| {
                let sends: Vec<_> = gets.clone().chain(asked(new)).collect();
                let answers = scene.answered(&sends);
                let [get, fill] = [answers[16], answers[17]];
                assert_eq!(get.end_kind, End::Miss);
                assert!([End::Stored, pressed].contains(&fill.end_kind), "{fill:?}");
                let ahead = answers[..16].iter().map(|hit| hit.end).min();
                assert!(ahead < Some(get.sent), "the get waited for a place");
                assert!(fill.sent >= get.end, "{fill:?} ahead of {get:?}");
                fill.end_kind == End::Stored
            });
            let again = scene.answered(&asked(new.expect("a fill that found room")));
            assert_eq!(again[0].end_kind, End::Hit);
            assert_eq!((again[1].end_kind, again[1].sent), (End::Unsent, 0));
        }
    });
}

#[test]
fn two_gets_that_miss_one_key_send_one_fill() {
    for split in [false, true] {
        each(Asked { split, ..PLAIN }, |mut scene| {
            ready(&mut scene);
            // Under load a get can reach the owner behind the other get's stored fill. It is then a hit, and the next key is asked.
            for key in 9..=40 {
                let fill = Planned {
                    behind: true,
                    ..send(Op::Fill, key, 0)
                };
                let sends = [send(Op::Get, key, 0), fill].repeat(2);
                scene.peer.offer(&sends).expect("the peer takes the phase");
                let begun = Instant::now();
                while split && scene.peer.most().0 < 2 {
                    assert!(begun.elapsed() < PATIENCE, "each thread holds its get");
                    loads::clock();
                }
                let mut answers = Vec::new();
                scene.turn_until(|scene| scene.peer.take(&mut answers).expect("the peer stands"));
                let ends: Vec<End> = answers.iter().map(|answer| answer.end_kind).collect();
                let fills = [ends[1], ends[3]];
                assert!(
                    fills == [End::Stored, End::Unsent] || fills == [End::Unsent, End::Stored],
                    "{split} {ends:?}"
                );
                if [ends[0], ends[2]] == [End::Miss; 2] {
                    return;
                }
            }
            panic!("no key had two misses, split {split}");
        });
    }
}

#[test]
fn an_owner_stopped_under_way_gets_its_buffers_back_and_each_send_an_answer() {
    each(PLAIN, |mut scene| {
        ready(&mut scene);
        let sends: Vec<_> = (1..=40).map(|key| send(Op::Fill, key, key % 2)).collect();
        scene.peer.offer(&sends).expect("the peer takes the phase");
        let mut answers = Vec::new();
        scene.turn_until(|scene| {
            scene.peer.take(&mut answers).expect("the peer stands");
            !answers.is_empty()
        });
        scene.owner.close(0);
        scene.turn_until(|scene| scene.owner.blockers().is_none());
        let Scene {
            owner,
            mut peer,
            rings,
            ..
        } = scene;
        let shutdown = owner
            .shutdown()
            .map_err(|_| "blockers")
            .expect("a drained owner");
        assert_eq!(shutdown.transport.inner.stop(), Ok(()));
        let begun = Instant::now();
        while !peer.take(&mut answers).expect("the peer stands") {
            assert!(begun.elapsed() < PATIENCE, "every send is answered");
        }
        assert_eq!(answers.len(), sends.len());
        let stored = answers.iter().filter(|a| a.end_kind == End::Stored).count();
        assert!(stored > 0 && stored < sends.len(), "{stored} stored");
        assert!(peer.offer(&sends).is_err());
        assert_eq!(peer.stop(), Ok(()));
        drop(rings);
    });
}

fn plain(header: &Header) -> Header {
    let timed = matches!(header.kind, Kind::PutBegin | Kind::Get);
    Header {
        remaining_ms: if timed { 0 } else { header.remaining_ms },
        owner_nonce: [0; 16],
        client_nonce: [0; 16],
        sequence: 0,
        request: 0,
        allocation: u64::from(header.allocation != 0),
        epoch: 0,
        tag: [0; 16],
        ..*header
    }
}

/// Every header field and body checksum is equal but for those that name the session, the send's sequence, the request
/// and the owner's fill serial. A frame that equals an earlier one counts once, a resend among them. An ACK ahead of the last fragment follows from how the fragments
/// fell into the peer's turns, as an ACK's grant does, so the case compares the last ACK of a get without its grant.
#[test]
fn all_forms_send_the_same_frames_for_the_same_requests() {
    let sent = [Form::Client, Form::Laid, Form::Unlaid].map(|form| {
        scene(Asked { form, ..PLAIN }, |mut scene| {
            ready(&mut scene);
            scene.seen.borrow_mut().clear();
            for (op, class) in [
                (Op::Fill, 0),
                (Op::Get, 0),
                (Op::Invalidate, 0),
                (Op::Get, 0),
                (Op::Fill, 1),
                (Op::Get, 1),
            ] {
                scene.answered(&[send(op, 1 + class, class)]);
            }
            scene.turn_until(|scene| {
                let seen = scene.seen.borrow();
                seen.last().is_some_and(|(last, _)| last.kind == Kind::Ack)
            });
            let mut frames: Vec<(Header, u32)> = Vec::new();
            for (header, crc) in scene.seen.borrow().iter() {
                // A request states the time it has left, so its retry on a loaded host states less and is the same frame.
                let timed = matches!(header.kind, Kind::PutBegin | Kind::Get);
                assert!(!timed || (1..=10_000).contains(&header.remaining_ms));
                let ack = header.kind == Kind::Ack;
                let frame = (
                    Header {
                        grant: if ack { 0 } else { header.grant },
                        ..plain(header)
                    },
                    *crc,
                );
                if !(ack && header.index < header.count) && !frames.contains(&frame) {
                    frames.push(frame);
                }
            }
            frames
        })
    });
    let order: Vec<_> = sent[0].iter().map(|(header, _)| header.kind).collect();
    let fill = |count| {
        [Kind::PutBegin, Kind::PutPrepare]
            .into_iter()
            .chain(std::iter::repeat_n(Kind::PutData, count))
    };
    let read = [Kind::Get, Kind::Ack];
    let expected: Vec<_> = fill(3)
        .chain(read)
        .chain([Kind::Invalidate])
        .chain(fill(1))
        .chain(read)
        .collect();
    assert_eq!(order, expected);
    assert_eq!((&sent[1], &sent[2]), (&sent[0], &sent[0]));
}

#[test]
fn each_form_puts_an_object_for_the_life_that_the_run_names() {
    for ttl_ms in [TTL_MS, 21_600_000] {
        each(Asked { ttl_ms, ..PLAIN }, |mut scene| {
            ready(&mut scene);
            scene.seen.borrow_mut().clear();
            scene.answered(&[send(Op::Fill, 1, 0), send(Op::Fill, 2, 1)]);
            let seen = scene.seen.borrow();
            let prepares = seen
                .iter()
                .filter(|(sent, _)| sent.kind == Kind::PutPrepare);
            let lives: Vec<u32> = prepares.map(|(sent, _)| sent.remaining_ms).collect();
            assert!(lives.len() >= 2, "{lives:?}");
            assert!(
                lives.iter().all(|life| *life == ttl_ms),
                "{ttl_ms}: {lives:?}"
            );
        });
    }
}

/// The sends begin 5 ms behind the phase, which leaves the peer time to lay their bodies. The first fill of a class tells
/// each session how the owner cuts such a body, so the case reads the second ones. The rings hold more buffers than the
/// peer leaves to its other frames.
#[test]
fn a_body_lies_ahead_of_its_fill_under_the_laid_form_alone() {
    for form in [Form::Client, Form::Laid, Form::Unlaid] {
        let asked = Asked {
            rings: (160, 64),
            form,
            ..PLAIN
        };
        scene(asked, |mut scene| {
            ready(&mut scene);
            for class in [0, 1] {
                let sends = [1, 2].map(|key| Planned {
                    at: 5_000_000,
                    ..send(Op::Fill, key + 2 * class, class)
                });
                scene.answered(&sends);
                for answer in scene.answered(&sends) {
                    assert_eq!(answer.end_kind, End::Stored);
                    assert_eq!(answer.copied, form != Form::Laid, "{form:?}");
                }
            }
        });
    }
}

/// The load judges such a fill's lateness from the miss's answer, so its BEGIN leaves behind that answer.
#[test]
fn a_fill_behind_a_get_of_its_own_key_waits_for_the_miss() {
    each(PLAIN, |mut scene| {
        ready(&mut scene);
        for paced in [false, true] {
            let sends: Vec<_> = (0..8)
                .map(|at| Planned {
                    at: if paced { 1 + at / 2 * 100_000 } else { 0 },
                    behind: at % 2 == 1,
                    ..send(
                        if at % 2 == 0 { Op::Get } else { Op::Fill },
                        10 * (1 + u8::from(paced)) + at as u8 / 2,
                        1,
                    )
                })
                .collect();
            for pair in scene.answered(&sends).chunks(2) {
                assert_eq!(
                    (pair[0].end_kind, pair[1].end_kind),
                    (End::Miss, End::Stored)
                );
                assert!(pair[1].sent >= pair[0].end, "{pair:?}");
            }
        }
    });
}

/// Two sessions keep 24 laid bodies each, so 64 fills that stay unsent fill both unless their buffers go back. The first
/// two fills tell each session how the owner cuts such a body.
#[test]
fn a_body_laid_for_a_fill_that_stays_unsent_gives_its_buffers_to_the_fills_behind_it() {
    let asked = Asked {
        rings: (160, 64),
        form: Form::Laid,
        ..PLAIN
    };
    // A loaded host can refuse a get, which is no miss, and can refuse a last fill or leave the peer no time to lay its body. Such a draw shows nothing, and the case draws again until both last fills took bodies that lay ready.
    let pressed = End::Refused(Status::RequestPressure as u8);
    let shown = (0..20).any(|_| {
        scene(asked, |mut scene| {
            ready(&mut scene);
            let fill = |key, at| Planned {
                at,
                ..send(Op::Fill, key, 1)
            };
            scene.answered(&[fill(1, 0), fill(2, 0)]);
            let mut sends = Vec::new();
            for at in (50..114).map(|ms| ms * 1_000_000) {
                let get = Planned {
                    at,
                    ..send(Op::Get, 1, 1)
                };
                let behind = Planned {
                    behind: true,
                    ..fill(1, at)
                };
                sends.extend([get, behind]);
            }
            sends.extend([fill(3, 200_000_000), fill(4, 200_000_000)]);
            let answers = scene.answered(&sends);
            let (pairs, last) = answers.split_at(128);
            for pair in pairs.chunks(2) {
                assert!([End::Hit, pressed].contains(&pair[0].end_kind), "{pair:?}");
                assert_eq!(pair[1].end_kind, End::Unsent);
            }
            (last.iter()).all(|fill| (fill.end_kind, fill.copied) == (End::Stored, false))
        })
    });
    assert!(shown, "both last fills take a laid body in one of 20 draws");
}

#[test]
fn a_send_due_while_its_place_is_taken_is_told_apart_from_one_the_peer_began_late() {
    const LAST: u64 = 20_000_000;
    for form in [Form::Client, Form::Laid, Form::Unlaid] {
        scene(Asked { form, ..PLAIN }, |mut scene| {
            ready(&mut scene);
            let fill = |(at, key)| Planned {
                at,
                ..send(Op::Fill, key, 0)
            };
            let sends = [(1, 1), (1, 2), (LAST, 3), (LAST, 4)].map(fill);
            let begin = scene.peer.offer(&sends).expect("the peer takes the phase");
            while loads::clock().expect("the monotonic clock reads") < begin + LAST + 5_000_000 {
                std::thread::yield_now();
            }
            let mut answers = Vec::new();
            scene.turn_until(|scene| scene.peer.take(&mut answers).expect("the peer stands"));
            let waited: Vec<_> = answers.iter().map(|answer| answer.waited).collect();
            assert_eq!(waited, [false, false, true, true], "{form:?}");
        });
    }
}

/// The owner stays idle for five `FetchConfig::DEFAULT_RETRY_US` intervals to test that the peer sends the GET only once.
#[test]
fn a_get_is_asked_once_however_long_the_owner_stands_still() {
    each(FINE, |mut scene| {
        ready(&mut scene);
        let begin = scene.peer.offer(&[send(Op::Get, 1, 0)]);
        let begin = begin.expect("the peer takes the phase");
        while loads::clock().expect("the monotonic clock reads") < begin + 15_000_000 {
            std::thread::yield_now();
        }
        let mut answers = Vec::new();
        scene.turn_until(|scene| scene.peer.take(&mut answers).expect("the peer stands"));
        assert_eq!(answers[0].end_kind, End::Miss);
        let seen = scene.seen.borrow();
        let gets = seen.iter().filter(|(head, _)| head.kind == Kind::Get);
        assert_eq!(gets.count(), 1);
    });
}

#[test]
fn a_get_refused_for_want_of_a_place_is_asked_again_and_keeps_its_first_instant() {
    each(
        Asked {
            short: true,
            ..PLAIN
        },
        |mut scene| {
            ready(&mut scene);
            scene.answered(&[send(Op::Fill, 1, 0)]);
            let begin = scene.peer.offer(&[send(Op::Get, 1, 0); 6]);
            let begin = begin.expect("the peer takes the phase");
            let clock = || loads::clock().expect("the monotonic clock reads");
            while clock() < begin + 5_000_000 {
                std::thread::yield_now();
            }
            let turned = clock();
            let mut answers = Vec::new();
            scene.turn_until(|scene| scene.peer.take(&mut answers).expect("the peer stands"));
            for answer in &answers {
                assert_eq!(answer.end_kind, End::Hit, "{answer:?}");
                assert!(answer.sent < turned, "{answer:?}");
                let waited = answer.end.saturating_sub(turned) / 1_000 >= ASK_AGAIN_US - 1;
                assert!(answer.asked_again == 0 || waited, "{answer:?}");
            }
            let again = answers.iter().filter(|answer| answer.asked_again > 0);
            assert_eq!(again.count(), 2, "one get of each session: {answers:?}");
        },
    );
}

/// Fills whose fragment `index` the owner loses `times` times, one behind the other, until one gives what `wanted`
/// takes.
fn lost(
    scene: &mut Scene<'_, '_, '_, '_>,
    (class, index, times): (u8, u32, u32),
    wanted: impl Fn(&Answer) -> bool,
) -> Answer {
    for key in (1..=20).map(|at| index as u8 * 20 + at) {
        scene.loses.set((key, index, times));
        let answer = scene.answered(&[send(Op::Fill, key, class)])[0];
        assert_eq!(answer.end_kind, End::Stored, "fragment {index}: {answer:?}");
        assert_eq!(scene.loses.get(), (key, index, 0), "the owner lost it");
        assert!(answer.again >= times, "fragment {index}: {answer:?}");
        if wanted(&answer) {
            return answer;
        }
    }
    panic!("no fill of twenty went again as it should: fragment {index}, {times} times");
}

/// The fill has three fragments. A receipt behind the first or the second names a later one, so the peer hears of the
/// loss; no receipt tells of the last one, and the peer's own wait finds it. Each form sends the lost fragment alone.
#[test]
fn a_fragment_that_the_owner_loses_goes_again_alone_and_the_fill_ends() {
    each(PLAIN, |mut scene| {
        ready(&mut scene);
        for index in 0..3 {
            lost(&mut scene, (0, index, 1), |answer| answer.again == 1);
        }
        assert_eq!(
            scene.answered(&[send(Op::Fill, 1, 0)])[0].end_kind,
            End::Stored
        );
    });
}

/// Twelve fragments went. Each step is an instant in microseconds, the receipt of base 1 that arrives then, if one does, and the fragments that the peer then owes again. A fragment left out goes again 500 us behind the first receipt that left it out, alone, and one that a later receipt names does not go. One that went again waits 3 ms for the next. Fragment 9 lies in the flow of fragment 1, so a receipt that names it shows fragment 1 lost.
#[test]
fn a_fragment_that_a_receipt_leaves_out_goes_again_alone_behind_the_client_s_gap_wait() {
    let mut put = Put::new((Step::Ready, 12), FRAGMENT_LEN, None);
    let steps: [(u64, Option<u64>, &[u32]); 14] = [
        (9_000, Some(0), &[]),
        (10_000, Some(0b1), &[]),
        (10_300, Some(0b11), &[]),
        (10_499, None, &[]),
        (10_500, None, &[1]),
        (11_000, Some(0b11), &[]),
        (13_400, Some(0b1011), &[]),
        (13_600, Some(0b1111), &[]),
        (13_900, None, &[]),
        (14_100, None, &[1]),
        (17_000, Some(0b1000_1111), &[]),
        (17_100, Some(0b1000_1111), &[1]),
        (17_499, None, &[]),
        (17_500, None, &[6, 7, 8]),
    ];
    for (step, (us, mask, owed)) in steps.into_iter().enumerate() {
        match mask {
            Some(mask) => put.receipt((1, mask), us * 1_000),
            None => assert_eq!(put.gap_ends(us * 1_000), !owed.is_empty(), "step {step}"),
        }
        assert_eq!(std::mem::take(&mut put.again), owed, "step {step}");
    }
}

/// The product's upload waits 3 ms each time. Five waits that doubled up to 24 ms would take 69 ms.
#[test]
fn each_form_waits_three_milliseconds_ahead_of_each_repeat() {
    each(FINE, |mut scene| {
        ready(&mut scene);
        let took = |answer: &Answer| answer.end - answer.first_data;
        let answer = lost(&mut scene, (0, 2, 5), |answer| took(answer) < 45_000_000);
        assert!(took(&answer) >= 14_900_000, "{answer:?}");
    });
}

/// The peer divides the sends by turns, so the four gets of one key fall two to each session. A book by the key would
/// give one get the instants of another.
#[test]
fn each_get_of_a_key_asked_four_times_at_once_has_its_own_instants() {
    each(PLAIN, |mut scene| {
        ready(&mut scene);
        scene.answered(&[send(Op::Fill, 1, 0)]);
        for _ in 0..50 {
            for answer in scene.answered(&[send(Op::Get, 1, 0); 4]) {
                assert_eq!(answer.end_kind, End::Hit);
                assert!(answer.sent > 0 && answer.sent <= answer.end, "{answer:?}");
            }
        }
    });
}

/// One place for fills. The second fill waits for it from its instant on. The third waits for its get's miss, and the
/// fourth finds the place free at its instant.
#[test]
fn a_fill_that_waits_for_its_get_s_miss_leaves_the_fill_behind_it_a_free_place() {
    let planned = |(at, op, key, behind)| Planned {
        at,
        behind,
        ..send(op, key, 0)
    };
    let sends = [
        (0, Op::Fill, 1, false),
        (10, Op::Fill, 2, false),
        (20, Op::Get, 3, false),
        (20, Op::Fill, 3, true),
        (60, Op::Fill, 4, false),
    ];
    let mut phase = Phase::of(
        (sends.map(planned).into(), (0..5).collect(), false),
        Arc::default(),
    );
    phase.begin = 1_000;
    let mut admit = |now: u64, mut places: usize| {
        let mut started = Vec::new();
        let kind = |send: &Planned| Ok(if send.op == Op::Get { GETS } else { LARGE_PUTS });
        let start = |at: usize, _, kind: usize| {
            let room = kind == GETS || places > 0;
            if room {
                places -= usize::from(kind == LARGE_PUTS);
                started.push(at);
            }
            room
        };
        phase
            .admit((now, now), kind, start)
            .expect("the phase admits");
        started
    };
    assert_eq!(admit(1_010, 1), [0]);
    assert_eq!(admit(1_030, 1), [2, 1]);
    assert_eq!(admit(1_060, 1), [4]);
    assert_eq!(phase.waited, [false, true, false, false, false]);
}

/// On a full volume each get has a fill behind it. The gets of a closed phase then fill the get places, and a fill without a
/// free place holds back the sends behind it.
#[test]
fn a_fill_that_waits_for_its_get_s_miss_holds_back_no_get_of_a_closed_phase() {
    let sends = [
        (Op::Get, 1, false),
        (Op::Fill, 1, true),
        (Op::Get, 2, false),
        (Op::Fill, 2, true),
        (Op::Get, 3, false),
        (Op::Fill, 3, true),
        (Op::Fill, 4, false),
        (Op::Get, 5, false),
    ];
    let planned = |(op, key, behind)| Planned {
        behind,
        ..send(op, key, 0)
    };
    let mut phase = Phase::of(
        (sends.map(planned).into(), (0..8).collect(), true),
        Arc::default(),
    );
    let admit = |phase: &mut Phase, mut gets: usize, mut fills: usize| {
        let mut started = Vec::new();
        let kind = |send: &Planned| Ok(if send.op == Op::Get { GETS } else { LARGE_PUTS });
        let start = |at: usize, _, kind: usize| {
            let places = if kind == GETS { &mut gets } else { &mut fills };
            let room = *places > 0;
            *places -= usize::from(room);
            started.extend(room.then_some(at));
            room
        };
        phase.admit((1, 1), kind, start).expect("the phase admits");
        started
    };
    assert_eq!(admit(&mut phase, 2, 1), [0, 2]);
    let ended = |end_kind| Answer {
        sent: 1,
        end: 2,
        end_kind,
        ..UNSENT
    };
    phase.answer(0, ended(End::Miss));
    phase.answer(2, ended(End::Hit));
    assert_eq!(
        admit(&mut phase, 2, 0),
        [4],
        "the fill of key 4 has no place"
    );
    assert_eq!(admit(&mut phase, 1, 1), [6, 7]);
    assert_eq!(admit(&mut phase, 0, 1), [1]);
    assert!(phase.left_out(3), "behind a hit");
}

#[test]
fn a_bounded_phase_holds_its_count_in_order_and_leaves_out_what_its_end_finds_unsent() {
    let mut sends = vec![
        send(Op::Get, 1, 0),
        send(Op::Get, 2, 0),
        send(Op::Get, 3, 0),
    ];
    sends.push(Planned {
        behind: true,
        ..send(Op::Fill, 3, 0)
    });
    sends.push(send(Op::Get, 4, 0));
    let mut phase = Phase::of((sends.into(), (0..5).collect(), true), Arc::default());
    phase = phase.bounded(Some(2), Some(1_000), 0);
    let ended = |end_kind| Answer {
        end_kind,
        ..super::loads_tests::answered(&send(Op::Get, 1, 0), 0, 0)
    };
    let admit = |phase: &mut Phase, now: u64| {
        let mut started = Vec::new();
        let start = |at: usize, _, _| {
            started.push(at);
            true
        };
        phase
            .admit((now, now), |_| Ok(GETS), start)
            .expect("the phase admits");
        started
    };
    assert_eq!(admit(&mut phase, 10), [0, 1]);
    assert!(admit(&mut phase, 20).is_empty());
    phase.answer(1, ended(End::Hit));
    assert_eq!(admit(&mut phase, 30), [2]);
    phase.answer(0, ended(End::Hit));
    assert_eq!(
        admit(&mut phase, 999),
        [4],
        "the fill waits for its get and holds back no get"
    );
    assert!(admit(&mut phase, 1_000).is_empty());
    phase.answer(2, ended(End::Miss));
    assert!(admit(&mut phase, 1_001).is_empty());
    let left: Vec<bool> = (0..5).map(|at| phase.left_out(at)).collect();
    assert_eq!(left, [false, false, false, true, false]);
}

/// The restart of the sealed order is such a phase: its sends fall due by the tape, one count holds its places, and it ends
/// behind three seconds. The get of the miss falls due behind the first of them, as the restart's first new key does. The
/// get that waits takes the place that the miss gives back. The fill then starts in the next place that comes free, one step
/// ahead of the end, and it is left out where none does.
#[test]
fn a_bounded_phase_starts_the_fill_of_a_miss_in_a_free_place_and_leaves_it_out_where_none_comes_ahead_of_its_end()
 {
    const DUE: u64 = 1_045_000_000;
    const END: u64 = 3_000_000_000;
    for free in [true, false] {
        let due = |send: Planned| Planned { at: DUE, ..send };
        let fill = Planned {
            behind: true,
            ..due(send(Op::Fill, 1, 0))
        };
        let get = |key| due(send(Op::Get, key, 0));
        let sends = vec![get(1), fill, get(2), get(3)];
        let mut phase = Phase::of((sends.into(), (0..4).collect(), false), Arc::default());
        phase = phase.bounded(Some(2), Some(END), 0);
        let ended = |end_kind| Answer {
            end_kind,
            ..super::loads_tests::answered(&get(1), 0, 0)
        };
        let admit = |phase: &mut Phase, now: u64| {
            let mut started = Vec::new();
            let start = |at: usize, _, _| {
                started.push(at);
                true
            };
            let kind = |send: &Planned| Ok([GETS, LARGE_PUTS][usize::from(send.op == Op::Fill)]);
            (phase.admit((now, now), kind, start)).expect("the phase admits");
            started
        };
        assert!(admit(&mut phase, DUE - 1).is_empty(), "ahead of the tape");
        assert_eq!(admit(&mut phase, DUE), [0, 2]);
        phase.answer(0, ended(End::Miss));
        assert_eq!(admit(&mut phase, DUE + 10), [3], "a waiting get goes first");
        assert!(admit(&mut phase, END - 2).is_empty(), "each place is taken");
        if free {
            phase.answer(2, ended(End::Hit));
        }
        let starts: &[usize] = if free { &[1] } else { &[] };
        assert_eq!(admit(&mut phase, END - 1), starts, "ahead of the end");
        phase.answer(3, ended(End::Hit));
        assert!(admit(&mut phase, END).is_empty(), "at the end");
        assert_eq!(phase.left_out(1), !free);
    }
}

/// How late a send may begin on `ebs`, `nvme` and `hdd`.
const LATE_NS: [u64; 3] = [5_000, 10_000, 1_000_000];

fn failed_of(late_ns: u64, begin: u64, sends: &[Planned], answers: &[Answer]) -> Option<String> {
    let mut stated = Stated::new(
        "restart",
        Pace::Given { flood: false },
        CLASSES.len(),
        late_ns,
    );
    stated.count(sends, 0, begin, answers, false);
    stated.judge();
    stated.failed
}

/// The clock of the bounded phase began ahead of its offer, and both gets fall due at the offer's own reading, which lies ahead of the thread's first one. The second get waits for the one place while the owner stands still. A phase that begins behind its offer has no such backlog.
#[test]
fn a_send_due_between_a_late_offer_and_the_thread_s_first_reading_waited() {
    const LEAD_NS: u64 = 50_000_000;
    let due = |at: u64| Planned {
        at,
        ..send(Op::Get, at as u8, 0)
    };
    let sends = [due(0), due(1)];
    for form in [Form::Laid, Form::Unlaid] {
        scene(Asked { form, ..PLAIN }, |mut scene| {
            ready(&mut scene);
            let answers = scene.answered(&sends);
            assert!(answers.iter().all(|answer| !answer.waited), "{form:?}");

            scene.peer.bound(Bound {
                most: Some(1),
                ..Bound::default()
            });
            let begins = |earliest: u64| earliest - LEAD_NS;
            let begin = scene.peer.offer_from(&sends, &begins);
            let begin = begin.expect("the peer takes the phase");
            let clock = || loads::clock().expect("the monotonic clock reads");
            while clock() < begin + 2_000_000 {
                std::thread::yield_now();
            }
            let mut answers = Vec::new();
            scene.turn_until(|scene| scene.peer.take(&mut answers).expect("the peer stands"));
            assert!(answers[1].sent > begin + 2_000_000, "{answers:?}");
            for late_ns in LATE_NS {
                let failed = failed_of(late_ns, begin, &sends, &answers);
                assert_eq!(failed, None, "{form:?} at {late_ns}: {answers:?}");
            }
        });
    }
}

/// Runs a phase of gets, each with its fill behind it, on a clock of its own: 64 gets a microsecond apart, then 2,000 that find each place free. A get takes 500 us and a fill 100 us, and at most eight run at once. The get `missed` misses, and the thread stands still for 2 ms behind its answer where `stands`. Returns whether the fill waited, and what the phase failed by at each of [`LATE_NS`].
fn with_one_miss(most: Option<u32>, missed: usize, stands: bool) -> (bool, [Option<String>; 3]) {
    const HEAD: u64 = 64;
    let dues = (0..HEAD).map(|get| get * 1_000);
    let dues = dues.chain((1..=2_000).map(|get| get * 5_000_000));
    let gets = dues.map(|at| Planned {
        at,
        ..send(Op::Get, 1, 0)
    });
    let sends: Vec<Planned> = gets
        .flat_map(|get| {
            let fill = Planned {
                op: Op::Fill,
                behind: true,
                ..get
            };
            [get, fill]
        })
        .collect();
    let mine = (0..sends.len() as u32).collect();
    let phase = Phase::of((sends.clone().into(), mine, false), Arc::default());
    let mut phase = phase.bounded(most, None, 0);
    phase.begin = BEGIN;
    let mut answers = vec![None; sends.len()];
    let mut flights: Vec<(u64, u64, usize)> = Vec::new();
    let mut now = BEGIN;
    while now != u64::MAX {
        let kind = |send: &Planned| Ok(if send.op == Op::Get { GETS } else { LARGE_PUTS });
        let start = |at: usize, _, kind: usize| {
            let room = flights.len() < 8;
            if room {
                let took = if kind == GETS { 500_000 } else { 100_000 };
                flights.push((now + took, now, at));
            }
            room
        };
        phase
            .admit((now, now), kind, start)
            .expect("the phase admits");
        let next = flights.iter().map(|&(end, ..)| end).min();
        now = next.unwrap_or(u64::MAX).min(phase.next_due());
        let mut stood = 0;
        flights.retain(|&(end, sent, at)| {
            if end > now {
                return true;
            }
            let fill = sends[at].op == Op::Fill;
            let answer = Answer {
                sent,
                wrote: sent,
                first_data: if fill { sent } else { 0 },
                end,
                end_kind: match fill {
                    true => End::Stored,
                    false if at == 2 * missed => End::Miss,
                    false => End::Hit,
                },
                ..super::loads_tests::answered(&sends[at], 0, 0)
            };
            phase.answer(at, answer);
            answers[at] = Some(Answer {
                waited: phase.waited[at],
                ..answer
            });
            stood += u64::from(stands && at == 2 * missed) * 2_000_000;
            false
        });
        now = now.saturating_add(stood);
    }
    let unsent = Answer {
        sent: 0,
        wrote: 0,
        end: 0,
        end_kind: End::Unsent,
        ..super::loads_tests::answered(&sends[0], 0, 0)
    };
    let answers: Vec<Answer> = answers
        .into_iter()
        .map(|answer| answer.unwrap_or(unsent))
        .collect();
    let failed = LATE_NS.map(|late_ns| failed_of(late_ns, BEGIN, &sends, &answers));
    (phase.waited[2 * missed + 1], failed)
}

/// The first get misses while 56 gets wait, and they take each place that comes free ahead of its fill, for 3.5 ms. A fill that finds its place free did not wait: the thread that stood still ahead of it is the one that was late. A phase with no bound flags no such fill.
#[test]
fn a_fill_that_the_gets_of_a_bounded_phase_keep_from_a_place_waited() {
    let stood = |ns: u64| {
        let stood = format!(
            "a send began {ns} ns behind its planned instant: its sender stood still for more than 1000000 ns"
        );
        [Some(stood.clone()), Some(stood), None]
    };
    assert_eq!(with_one_miss(Some(8), 0, false), (true, [None, None, None]));
    assert_eq!(with_one_miss(None, 0, false), (false, stood(3_500_000)));
    assert_eq!(with_one_miss(Some(8), 164, true), (false, stood(2_000_000)));
}

fn told() -> Told {
    Told {
        owner_refused: json!({}),
        hashed: (0, 0),
        evicted: 0,
        record_waits: 0,
        command_waits: 0,
        journal_least_room: None,
        dropped_by: json!({}),
        work: json!({}),
        turned_away: 0,
        passes: json!({}),
        drain: Value::Null,
        commands: json!({}),
        stands: "as laid",
        index: 1,
    }
}

/// The owner stands still until the send's instant has passed, so the send's first frame is the one frame that can lie
/// in a posted buffer before the send's scheduled instant.
///
/// For a fill, `laid_ahead` counts each such frame as one header and one ring-count raise, with zero fragments handed over, and the failure names those three counts. Reporting zeros in `laid_ahead` hides the planted early fill.
#[test]
fn a_first_frame_written_ahead_of_its_instant_is_counted_and_fails_the_phase() {
    const AT: u64 = 5_000_000;
    for (form, watched) in [
        (Form::Laid, false),
        (Form::Unlaid, false),
        (Form::Laid, true),
    ] {
        for (op, ahead) in [(Op::Get, (0, 0)), (Op::Fill, (0, 0)), (Op::Fill, (2, 0))] {
            let asked = Asked {
                rings: (160, 64),
                form,
                watched,
                ahead,
                ..PLAIN
            };
            scene(asked, |mut scene| {
                ready(&mut scene);
                let mut run = |early_ns: u64| {
                    let sends = [Planned {
                        at: AT,
                        ..send(op, 1, 1)
                    }];
                    scene.peer.plant(early_ns);
                    let begin = scene.peer.offer(&sends).expect("the peer takes the phase");
                    let passed = begin + AT + 1_000_000;
                    while loads::clock().expect("the monotonic clock reads") < passed {
                        std::thread::yield_now();
                    }
                    let mut answers = Vec::new();
                    scene.turn_until(|scene| {
                        scene.peer.take(&mut answers).expect("the peer stands")
                    });
                    let mut stated = Stated::new("sends", Pace::Half(100), CLASSES.len(), u64::MAX);
                    stated.count(&sends, 0, begin, &answers, false);
                    stated.judge();
                    (answers[0], stated, begin + AT)
                };
                let (timely, mut stated, instant) = run(0);
                assert!(
                    (instant..=timely.sent).contains(&timely.wrote),
                    "{form:?} {watched} {op:?}: {timely:?} with the instant {instant}"
                );
                assert_eq!(timely.written_ahead, 0, "{form:?} {watched} {op:?}");
                assert_eq!(timely.ahead, [0; 3], "{form:?} {watched} {op:?}");
                assert_eq!(stated.failed, None, "{form:?} {watched} {op:?}");
                let phase = stated.json(told());
                assert_eq!(phase["frames_written_ahead"], 0);
                let laid = &phase["laid_ahead"];
                let zeros = [&laid["headers"], &laid["counts"], &laid["commands"]];
                assert_eq!(zeros, [&json!(0); 3], "{form:?} {watched} {op:?}");
                let (early, mut stated, instant) = run(1_000);
                let first_early = watched || early.wrote < instant;
                assert!(
                    first_early && (1..=early.sent).contains(&early.wrote),
                    "{form:?} {watched} {op:?}: {early:?} with the instant {instant}"
                );
                let frames = if ahead.0 > 0 { 3 } else { 1 };
                assert_eq!(
                    early.written_ahead, frames,
                    "{form:?} {watched} {op:?}: {early:?}"
                );
                let fill = op == Op::Fill;
                let fragments = u16::from(ahead.0 > 0 && early.wrote < instant);
                let named = match fill {
                    true => format!(
                        "send 0, a fill, had ahead of its planned instant: headers {frames}, raises of a count {frames}, commands at most {fragments}"
                    ),
                    false => format!(
                        "{frames} frames of send 0 were written into a posted buffer ahead of its planned instant"
                    ),
                };
                assert_eq!(stated.failed, Some(named), "{form:?} {watched} {op:?}");
                let ahead = if fill {
                    [frames, frames, fragments]
                } else {
                    [0; 3]
                };
                assert_eq!(early.ahead, ahead, "{form:?} {watched} {op:?}");
                let phase = stated.json(told());
                assert_eq!(phase["frames_written_ahead"], frames);
                let laid = &phase["laid_ahead"];
                let counts = [&laid["headers"], &laid["counts"], &laid["commands"]];
                assert_eq!(counts, ahead.map(|count| json!(count)).each_ref());
                let words = [&laid["commands_are"], &laid["into"], &laid["by"]];
                let said = [
                    "at most: the fragments handed over ahead of the instant",
                    "posted buffers alone",
                    "off the thread and the processor of the owner",
                ];
                assert_eq!(words.map(Value::as_str), said.map(Some));
            });
        }
    }
}

/// For a fill of two or more fragments, `begin` sends PREPARE with BEGIN when the owner's READY states 1 in both bytes of `put_ahead`. That PREPARE has `flags = 1` and `allocation = 0`.
#[test]
fn a_fill_of_three_fragments_sends_its_flagged_prepare_with_its_begin_where_the_owner_states_its_word()
 {
    const AT: u64 = 5_000_000;
    const FLAGGED: u8 = 1;
    for (prepares, ahead, watched, class, with_prepare) in [
        (Prepares::Begin, (1, 1), false, 0, true),
        (Prepares::Begin, (2, 1), false, 0, true),
        (Prepares::Begin, (1, 1), true, 0, true),
        (Prepares::Authority, (1, 1), false, 0, false),
        (Prepares::Begin, (0, 0), false, 0, false),
        (Prepares::Begin, (2, 0), false, 0, false),
    ] {
        let asked = Asked {
            rings: (160, 64),
            form: Form::Laid,
            watched,
            prepares,
            ahead,
            ..PLAIN
        };
        let row = format!("{prepares:?} {ahead:?} {watched} {class}");
        scene(asked, |mut scene| {
            ready(&mut scene);
            scene.seen.borrow_mut().clear();
            let fill = Planned {
                at: AT,
                ..send(Op::Fill, 1, class)
            };
            let fill = scene.answered(&[fill])[0];
            let ended = (fill.end_kind, fill.with_prepare);
            assert_eq!(ended, (End::Stored, with_prepare), "{row}: {fill:?}");
            assert_eq!((fill.written_ahead, fill.ahead), (0, [0; 3]), "{row}");
            let control: Vec<_> = (scene.seen.borrow().iter())
                .filter(|(frame, _)| matches!(frame.kind, Kind::PutBegin | Kind::PutPrepare))
                .map(|(frame, _)| (frame.kind, frame.flags, frame.allocation != 0))
                .collect();
            let prepare = match with_prepare {
                true => (Kind::PutPrepare, FLAGGED, false),
                false => (Kind::PutPrepare, 0, true),
            };
            let at = control
                .iter()
                .position(|(kind, ..)| *kind == Kind::PutPrepare);
            let at = at.unwrap_or_else(|| panic!("{row}: no PREPARE in {control:?}"));
            let begins = control[..at].iter();
            let begins = begins.filter(|frame| **frame == (Kind::PutBegin, 0, false));
            assert!(
                at >= 1 && begins.count() == at,
                "{row}: a BEGIN, or the same BEGIN again, stands ahead of the first PREPARE: {control:?}"
            );
            assert_eq!(control[at], prepare, "{row}: {control:?}");
            let hit = scene.answered(&[send(Op::Get, 1, class)])[0];
            assert_eq!(hit.end_kind, End::Hit, "{row}");
        });
    }
}

#[test]
fn a_small_fill_s_data_is_taken_in_the_turn_of_its_begin_where_the_ready_states_a_count() {
    const AT: u64 = 5_000_000;
    const FLAGGED: u8 = 1;
    let forms = [
        (Form::Client, false),
        (Form::Laid, false),
        (Form::Unlaid, false),
        (Form::Laid, true),
    ];
    let begin = (Kind::PutBegin, 0, false, 0);
    let together = [
        begin,
        (Kind::PutPrepare, FLAGGED, false, 1),
        (Kind::PutData, FLAGGED, false, 0),
    ];
    let apart = [
        begin,
        (Kind::PutPrepare, 0, true, 0),
        (Kind::PutData, 0, true, 0),
    ];
    for (ahead, first, frames) in [((2, 0), 3, together), ((0, 0), 1, apart)] {
        let sent = forms.map(|(form, watched)| {
            let asked = Asked {
                rings: (160, 64),
                form,
                watched,
                ahead,
                ..PLAIN
            };
            let row = format!("{ahead:?} {form:?} {watched}");
            scene(asked, |mut scene| {
                ready(&mut scene);
                let puts = |scene: &Scene<'_, '_, '_, '_>| {
                    let seen = scene.seen.borrow();
                    let puts = seen.iter().filter(|(frame, _)| frame.kind.is_put());
                    puts.copied().collect::<Vec<_>>()
                };
                let mut last = (0, Vec::new());
                for _ in 0..20 {
                    scene.seen.borrow_mut().clear();
                    let fill = Planned {
                        at: AT,
                        ..send(Op::Fill, 1, 1)
                    };
                    let begin = scene.peer.offer(&[fill]).expect("the peer takes the phase");
                    let instant = begin + AT;
                    while loads::clock().expect("the monotonic clock reads") < instant + 2_000_000 {
                        std::thread::yield_now();
                    }
                    scene.turn_until(|scene| !puts(scene).is_empty());
                    let turn = puts(&scene).len();
                    let mut answers = Vec::new();
                    scene.turn_until(|scene| {
                        scene.peer.take(&mut answers).expect("the peer stands")
                    });
                    let fill = answers[0];
                    assert_eq!(fill.end_kind, End::Stored, "{row}: {fill:?}");
                    let hit = scene.answered(&[send(Op::Get, 1, 1)])[0];
                    assert_eq!(hit.end_kind, End::Hit, "{row}");
                    let puts = puts(&scene);
                    let named = puts.iter().map(|(frame, _)| {
                        let serial = frame.allocation != 0;
                        (frame.kind, frame.flags, serial, frame.grant)
                    });
                    last = (turn, named.collect());
                    if last.0 != first || last.1 != frames {
                        continue;
                    }
                    let instants = [instant, fill.sent, fill.first_data, fill.end];
                    assert!(instants.is_sorted(), "{row}: {instants:?}");
                    assert_eq!((fill.again, fill.written_ahead), (0, 0), "{row}");
                    let laid = (fill.ahead, fill.copied);
                    assert_eq!(laid, ([0; 3], form != Form::Laid), "{row}");
                    let with_prepare = form != Form::Client && first > 1;
                    let with = (fill.with_prepare, fill.with_data);
                    assert_eq!(with, (with_prepare, first > 1), "{row}");
                    let plain = puts.iter().map(|(frame, crc)| (plain(frame), *crc));
                    return plain.collect::<Vec<_>>();
                }
                panic!("{row}: no fill of twenty sent {first} frames in its first turn and {frames:?} in all: {last:?}");
            })
        });
        for frames in &sent[1..] {
            assert_eq!(frames, &sent[0], "{ahead:?}");
        }
    }
}

#[test]
fn a_fragment_that_left_with_its_begin_and_was_lost_goes_again_alone() {
    let asked = Asked {
        ahead: (2, 0),
        ..PLAIN
    };
    each(asked, |mut scene| {
        ready(&mut scene);
        lost(&mut scene, (1, 0, 1), |answer| answer.again == 1);
    });
}

/// The closed fills tell each session how the owner cuts a body, so the paced ones are sent from their laid buffers.
/// Under the word `memory` the session cleans and invalidates the lines of each fragment's body behind its copy. The gets
/// compare every byte, so a hit shows that the owner read the bytes that the copy wrote. A push that dropped a line's
/// bytes fails the hit.
#[test]
fn a_body_whose_laid_lines_were_pushed_out_to_memory_is_stored_as_the_load_has_it() {
    for lines in [LaidLines::Cache, LaidLines::Memory] {
        let asked = Asked {
            rings: (160, 64),
            form: Form::Laid,
            lines,
            ..PLAIN
        };
        scene(asked, |mut scene| {
            ready(&mut scene);
            for class in [0, 1] {
                let fills = |at: u64| {
                    [1, 2].map(|key| Planned {
                        at,
                        ..send(Op::Fill, key + 2 * class, class)
                    })
                };
                scene.answered(&fills(0));
                for fill in scene.answered(&fills(5_000_000)) {
                    let ended = (fill.end_kind, fill.copied);
                    assert_eq!(ended, (End::Stored, false), "{lines:?}");
                }
                let gets = [1, 2].map(|key| send(Op::Get, key + 2 * class, class));
                for hit in scene.answered(&gets) {
                    assert_eq!(hit.end_kind, End::Hit, "{lines:?}");
                }
            }
        });
    }
}

/// The closed fills tell each session how the owner cuts a body, so the paced ones are sent from their laid buffers. The
/// owner's tag check covers the body, so the fragment with the changed byte is the one datagram it refuses. The gets compare
/// every byte, so a hit shows that the owner stored the body as the load has it. A peer that changes no byte, an owner
/// that stores the changed one and a record that names another fill each fail the case. A draw in which the peer's thread
/// stood still over the fills' instant changes no byte, and the case draws again.
///
/// Each draw reads all four keys back and fails if the owner stored a changed body. The rings lose no datagram, so the
/// changed one of a draw reaches the owner. Where the owner stood still, a sound copy of the fragment can come in the same
/// receive call or in a later call of the same turn. The copy of the same call takes the place of the changed fragment,
/// whose body the owner declines unread. A body of one fragment is the exception: the owner checks its fragments itself at
/// the end of their group, so it can refuse the changed one beside a copy of the same call. The copy of a later call can
/// come ahead of the check of the body or behind it. Each draw holds the owner's counts to that. Beside a copy or a decline
/// a refusal is no evidence of its own, so the case draws again until the changed fragment stood alone in its turn and the
/// owner declined nothing. The one refusal is then the changed fragment's: an owner that stored it fails the gets.
#[test]
fn the_owner_refuses_the_one_fill_whose_laid_body_has_a_changed_byte_and_none_without_it() {
    const AT: u64 = 5_000_000;
    let refused = |scene: &Scene<'_, '_, '_, '_>| {
        let report = scene.owner.report();
        let by = |reason: DropReason| report.dropped_by[reason as usize];
        by(DropReason::Unauthenticated) + by(DropReason::Body)
    };
    let declined = |scene: &Scene<'_, '_, '_, '_>| {
        scene.owner.report().dropped_by[DropReason::Declined as usize]
    };
    for (ahead, class, changes) in [
        ((0, 0), 0, false),
        ((0, 0), 0, true),
        ((0, 0), 1, false),
        ((0, 0), 1, true),
        ((2, 0), 1, false),
        ((2, 0), 1, true),
    ] {
        let asked = Asked {
            rings: (160, 64),
            form: Form::Laid,
            changes,
            ahead,
            ..FINE
        };
        scene(asked, |mut scene| {
            ready(&mut scene);
            let fills = |at: u64| {
                [1, 2, 3, 4].map(|key| Planned {
                    at,
                    ..send(Op::Fill, key, class)
                })
            };
            scene.answered(&fills(0));
            let sends = fills(AT);
            let gets = [1, 2, 3, 4].map(|key| send(Op::Get, key, class));
            let mut drawn_so_far = Vec::new();
            let mut draw = || {
                let before = (refused(&scene), declined(&scene));
                scene.parts.borrow_mut().clear();
                let begin = scene.peer.offer(&sends).expect("the peer takes the phase");
                let mut answers = Vec::new();
                scene.turn_until(|scene| scene.peer.take(&mut answers).expect("the peer stands"));
                let ends = answers.iter().map(|answer| answer.end_kind);
                assert!(ends.eq([End::Stored; 4]), "{class} {changes}: {answers:?}");
                let mut stated = Stated::new("fills", Pace::Half(100), CLASSES.len(), u64::MAX);
                stated.count(&sends, 0, begin, &answers, false);
                stated.judge();
                assert_eq!(stated.failed, None, "{class} {changes}");
                let told = Told {
                    dropped_by: json!({"Unauthenticated": 1}),
                    ..told()
                };
                let said = stated.json(told)["changed_byte"].clone();
                let changed: Vec<_> = (answers.iter().enumerate())
                    .filter_map(|(at, answer)| Some((at, answer.changed?, answer.copied)))
                    .collect();
                let declines = declined(&scene) - before.1;
                let refusals = refused(&scene) - before.0;
                let parts = scene.parts.borrow();
                let arrived: Vec<_> = parts.iter().filter(|part| !part.sound).collect();
                let spoilt: Vec<_> = (arrived.iter())
                    .map(|spoilt| {
                        let copies = parts.iter().filter(|part| {
                            part.sound
                                && part.named() == spoilt.named()
                                && part.taken.0 == spoilt.taken.0
                        });
                        let beside = copies.clone().filter(|part| part.taken == spoilt.taken);
                        [beside.count(), copies.count()]
                    })
                    .collect();
                let counts = format!(
                    "{ahead:?} {class}: {refusals} refused, {declines} declined, {} changed, and beside each changed datagram that arrived the sound copies of its call and of its turn: {spoilt:?}",
                    changed.len()
                );
                assert!(
                    (arrived.iter().map(|part| part.header.key))
                        .eq(changed.iter().map(|(at, ..)| sends[*at].key)),
                    "the changed datagram of the fill that states it is lost: {counts}"
                );
                let checked_beside_a_copy = arrived.iter().all(|part| part.header.count == 1);
                drop(parts);
                let judged = refusals == changed.len() as u64;
                let unread = refusals == 0 && declines > 0;
                assert!(
                    match spoilt[..] {
                        [[0, 0]] | [] => judged,
                        [[beside, _]] => unread || judged && (beside == 0 || checked_beside_a_copy),
                        _ => false,
                    },
                    "{counts}"
                );
                let alone = spoilt == [[0, 0]] && declines == 0;
                let hits = scene.answered(&gets);
                let hits: Vec<_> = hits.iter().map(|answer| answer.end_kind).collect();
                assert_eq!(hits, [End::Hit; 4], "{class} {changes}");
                drawn_so_far.push(counts);
                (changed, refusals, said, stated.offered, alone)
            };
            if changes {
                let drawn = (0..20).map(|_| draw()).find(|drawn| drawn.4);
                let Some((changed, refusals, said, offered, _)) = drawn else {
                    panic!(
                        "no draw whose changed fragment stood alone in its turn, with no decline: {drawn_so_far:#?}"
                    );
                };
                let middle = [LARGE.min(crate::net::FRAGMENT_LEN), SMALL][usize::from(class)] / 2;
                let [(at, byte, copied)] = changed[..] else {
                    panic!("one fill has a changed byte: {changed:?}");
                };
                assert_eq!((refusals, byte, copied), (1, middle, true), "{class}");
                let stored = "stored from a second copy of the body";
                let owner = json!({"Unauthenticated": 1});
                let record =
                    json!({"send": at, "byte": middle, "ended": stored, "owner_dropped": owner});
                assert_eq!((said, offered), (record, 3), "{class}");
            } else {
                let (changed, refusals, said, offered, _) = draw();
                assert_eq!((&changed[..], refusals), (&[][..], 0), "{class}");
                assert_eq!((said, offered), (Value::Null, 4), "{class}");
            }
        });
    }
}

#[test]
fn a_fill_of_three_fragments_hands_its_window_over_behind_its_prepare_at_the_instant() {
    const AT: u64 = 5_000_000;
    for (prepares, window, watched, ahead) in [
        (Prepares::Window, 2, false, 2),
        (Prepares::Window, 2, true, 2),
        (Prepares::Whole, 4, false, 3),
        (Prepares::Whole, 4, true, 3),
        (Prepares::Window, 1, false, 0),
        (Prepares::Authority, 4, false, 0),
    ] {
        let asked = Asked {
            rings: (160, 64),
            form: Form::Laid,
            watched,
            prepares,
            ahead: (1, window),
            ..PLAIN
        };
        let row = format!("{prepares:?} {window} {watched}");
        scene(asked, |mut scene| {
            ready(&mut scene);
            let mut kept_up = false;
            for key in (1..=4).cycle().take(60) {
                scene.seen.borrow_mut().clear();
                let at = Planned {
                    at: AT,
                    ..send(Op::Fill, key, 0)
                };
                let fill = scene.answered(&[at])[0];
                assert_eq!(fill.end_kind, End::Stored, "{row}: {fill:?}");
                assert_eq!(fill.with_prepare, ahead > 0, "{row}");
                assert_eq!((fill.written_ahead, fill.ahead), (0, [0; 3]), "{row}");
                let hit = scene.answered(&[send(Op::Get, key, 0)])[0];
                assert_eq!(hit.end_kind, End::Hit, "{row}");
                let seen = scene.seen.borrow();
                let begun = seen.iter().rev();
                let mut begun = begun.filter(|(frame, _)| frame.kind == Kind::PutBegin);
                let own = begun.next().expect("the fill's BEGIN").0.request;
                let frames: Vec<_> = (seen.iter())
                    .filter(|(frame, _)| frame.request == own)
                    .map(|(frame, _)| (frame.kind, frame.flags, frame.grant, frame.index))
                    .filter(|frame| {
                        matches!(frame.0, Kind::PutBegin | Kind::PutPrepare | Kind::PutData)
                    })
                    .collect();
                drop(seen);
                let flag = u8::from(ahead > 0);
                let from = frames.iter().position(|frame| frame.0 == Kind::PutData);
                let (lead, data) = frames.split_at(from.expect("the fill's fragments"));
                let mut lengths = lead.iter().filter(|frame| frame.0 != Kind::PutBegin);
                assert_eq!(lead[0].0, Kind::PutBegin, "{row}: {frames:?}");
                assert_eq!(
                    lengths.next(),
                    Some(&(Kind::PutPrepare, flag, ahead, 0)),
                    "{row}: a PREPARE of {ahead} ahead of each fragment: {frames:?}"
                );
                assert!(
                    lengths.all(|frame| frame.1 <= flag && frame.2 == ahead),
                    "{row}: {frames:?}"
                );
                let flagged = data.iter().filter(|frame| frame.1 == 1);
                assert!(
                    flagged.clone().all(|frame| frame.3 < ahead),
                    "{row}: {frames:?}"
                );
                let sent = |index: u32| (Kind::PutData, u8::from(index < ahead), 0, index);
                kept_up = data == [0, 1, 2].map(sent);
                if kept_up {
                    break;
                }
            }
            assert!(
                kept_up,
                "{row}: in 60 fills no window left whole ahead of the answers"
            );
        });
    }
}

#[test]
fn a_body_of_thirty_fragments_leaves_sixteen_in_a_piece() {
    const FRAGMENTS: u32 = 30;
    let classes = [Class {
        metadata: 48,
        body: 241_011,
    }];
    let body = vec![7; classes[0].staged()];
    let asked = Asked {
        rings: (64, 64),
        prepares: Prepares::Whole,
        ahead: (1, 32),
        ..PLAIN
    };
    ground(asked, |mut ground| {
        let [port, _other] = Far::over(Arc::clone(&ground.rings)).ports;
        let load = (&body[..], &classes[..]);
        let mut session = Ahead::new(
            (0, port),
            &ground.wire,
            load,
            asked.lines,
            (asked.prepares, asked.ttl_ms),
        )
        .expect("a session");
        let clock = || loads::clock().expect("the monotonic clock reads");
        let begun = Instant::now();
        while !session.active() {
            session.greet(clock());
            ground.owner.poll(clock() / 1_000);
            session.receive().expect("the session stands");
            assert!(begun.elapsed() < PATIENCE, "the session opens");
        }
        let fill = Planned {
            body: (0, body.len() as u32),
            ..send(Op::Fill, 1, 0)
        };
        let now = clock();
        assert!(session.start((0, fill), LARGE_PUTS, (now, now)));
        session.flush(now).expect("the BEGIN and the PREPARE leave");
        let pieces = [(); 2].map(|()| {
            ground.seen.borrow_mut().clear();
            assert!(session.data().expect("the session stands"));
            for _ in 0..8 {
                ground.owner.poll(clock() / 1_000);
            }
            let seen = ground.seen.borrow();
            let data = seen.iter().filter(|(frame, _)| frame.kind == Kind::PutData);
            data.map(|(frame, _)| frame.index).collect::<Vec<_>>()
        });
        let whole: [Vec<u32>; 2] = [(0..16).collect(), (16..FRAGMENTS).collect()];
        assert_eq!(pieces, whole);
    });
}

/// How many whole pages between two addresses are in memory, and how many there are.
fn resident(range: std::ops::Range<usize>) -> (usize, usize) {
    const PAGE: usize = 4_096;
    let start = range.start.next_multiple_of(PAGE);
    let length = range.end / PAGE * PAGE - start;
    let mut pages = vec![0_u8; length / PAGE];
    // SAFETY: the kernel reads no byte of the range, and `pages` has one byte for each page of it.
    let read = unsafe { libc::mincore(start as *mut libc::c_void, length, pages.as_mut_ptr()) };
    assert_eq!(read, 0, "{}", std::io::Error::last_os_error());
    let held = pages.iter().filter(|page| **page & 1 == 1).count();
    (held, pages.len())
}

#[test]
fn a_phase_meets_no_page_of_its_lists_for_the_first_time_behind_its_begin() {
    let sends = 1 << 22;
    let phase = Phase::of(
        ([send(Op::Get, 1, 0)].into(), vec![0; sends], false),
        Arc::default(),
    );
    let list = phase.waited.as_ptr_range();
    let (held, pages) = resident(list.start as usize..list.end as usize);
    assert_eq!((held, pages > 1_000), (pages, true));
    let mut left = std::collections::VecDeque::new();
    peer::Shared::default().readied(&mut left, sends);
    left.push_back(UNSENT);
    let first = left.as_slices().0.as_ptr() as usize;
    let queued = first..first + (1 << 16) * size_of::<Answer>();
    let (held, pages) = resident(queued);
    assert_eq!((held, pages > 1_000), (pages, true));
}

#[test]
fn a_phase_that_has_its_answers_is_kept_until_the_next_offer() {
    let sends: Arc<[Planned]> = [send(Op::Get, 1, 0), send(Op::Get, 2, 0)].into();
    let shared = peer::Shared::default();
    let mut phase = Phase::of((Arc::clone(&sends), vec![0, 1], true), Arc::default());
    for at in 0..2 {
        assert!(!phase.publish(&shared));
        phase.answer(at, super::loads_tests::answered(&sends[at], 0, 0));
    }
    assert!(phase.publish(&shared));
    shared.keep(phase);
    assert_eq!((shared.keeps(), Arc::strong_count(&sends)), (Some(2), 2));
    shared.readied(&mut std::collections::VecDeque::new(), 2);
    assert_eq!((shared.keeps(), Arc::strong_count(&sends)), (None, 1));
}

/// Ends the shared watching thread of a case whose check fails.
struct Stops([Arc<peer::Shared>; 2]);

impl Drop for Stops {
    fn drop(&mut self) {
        self.0.iter().for_each(|shared| shared.stops());
    }
}

/// Whether the datagram that `port` hands over at once reaches its owner within `wait`.
fn crosses<'a>(
    owner: &mut Memory<'a>,
    port: &mut Port,
    pool: &PacketPool<'a>,
    wait: Duration,
) -> bool {
    let mut taken = || {
        let (mut into, mut meta) = ([const { None }; 4], [Received::default(); 4]);
        owner
            .receive(pool, &mut into, &mut meta)
            .expect("open rings")
    };
    assert_eq!(taken(), 0, "a receive with nothing sent posts the buffers");
    let mut inside = port.enter().expect("open rings");
    let posted = inside.acquire().expect("a posted buffer");
    inside.hand_at(posted, b"timed", loads::clock().expect("a reading"), &[]);
    drop(inside);
    let until = Instant::now() + wait;
    while Instant::now() < until {
        if taken() > 0 {
            return true;
        }
        std::thread::yield_now();
    }
    false
}

/// A thread that ended at the first owner's stop would leave the second owner's datagram in its ring, and one that kept
/// the stopped owner's lanes would hand that owner's over.
#[test]
fn a_shared_watching_thread_leaves_a_stopped_owner_and_serves_the_other_on() {
    let cpus = crate::host::plan::recovery_cpus().unwrap().0;
    let cpu = cpus.cpus().last().expect("a processor of this process");
    let packets = [(); 2].map(|()| packet_arena(8, 16384));
    let pools = [0, 1].map(|at| {
        PacketPool::new(&packets[at], PoolKind::PacketReceive, 6).expect("a receive pool")
    });
    let shared = Stops([(); 2].map(|()| Arc::default()));
    let mut sides = [0, 1].map(|at| {
        let rings = Rings::new(4, 4);
        let owner = Memory::over(Arc::clone(&rings));
        let mut far = Far::over(rings);
        let watcher = far.watcher(4);
        Board::join(cpu, watcher, &shared.0[at]).expect("the thread on the processor");
        let [port, _] = far.ports;
        (owner, port)
    });
    let mut served = |at: usize, wait: Duration| {
        let (owner, port) = &mut sides[at];
        crosses(owner, port, &pools[at], wait)
    };
    assert_eq!([0, 1].map(|at| served(at, PATIENCE)), [true; 2]);
    shared.0[0].stops();
    assert!(peer::left(&shared.0[0], PATIENCE), "the stopped owner");
    assert!(!peer::left(&shared.0[1], Duration::ZERO), "the other one");
    assert!(served(1, PATIENCE), "the thread serves the other owner on");
    assert!(!served(0, Duration::from_millis(50)));
    shared.0[1].stops();
    assert!(peer::left(&shared.0[1], PATIENCE), "the last owner");
}

/// An owner whose watching thread stands still ends with an error in place of a wait for good.
#[test]
fn the_wait_for_a_watching_thread_to_leave_an_owner_ends() {
    let (began, wait) = (Instant::now(), Duration::from_millis(20));
    assert!(!peer::left(&peer::Shared::default(), wait));
    assert!(began.elapsed() >= wait);
}
}
