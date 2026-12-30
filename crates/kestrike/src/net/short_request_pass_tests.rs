//! One peer reads at most one fragment per request while other peers each read one extent per request. The owner runs over the simulated link and device with the serving plan's values: eight request slots, four per peer, a window of four, a batch of eight, and a pacer set to 10 million datagrams per second. The [`AttachShape::EBS`] read-response buffers hold one extent per command.
//!
//! Each case counts turns, frames and wire bytes. A turn spans one poll of each client and one poll of the owner at the case's clock step. The owner's transport reports a scripted allowance count.
//!
//! The cases over a serve core alone read the order of a poll's frames: the pass, the frames that go ahead for a read with fewer fragments left than the read at the round's cursor, and the round's own order.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::sim::round::{Act, Actor, push_each, round};
use crate::storage::owner_fixture::{
    Device, SimControl, SimDisk, TestPlatform, publish, storage_of_extents,
};
use crate::storage::volume_fixture::{maintenance_len, pools_on};
use crate::storage::{AttachShape, EngineBudget};

use super::auth::KeyEntry;
use super::client::{Client, ClientConfig, ClientMemory, SessionState};
use super::datagram::{DatagramError, Datagrams, FRAME_OVERHEAD, Outgoing, PeerId, Received};
use super::fetch::{FetchConfig, Outcome, Releases};
use super::frame::{Header, Kind, Status};
use super::link::{Faults, LinkEnd, Net, network};
use super::owner::{Bundle, Keys, Owner, OwnerConfig};
use super::owner_tests::{ENDPOINT, Mux, OWNER, key, payload, pool};
use super::pace::Shaper;
use super::packet::{PacketLease, PacketPool};
use super::put::PutConfig;
use super::requests::{RequestId, RequestTable};
use super::serve::{FEWER_AHEAD, GetOutcome, Manifest, ReadEnd};
use super::serve_tests::{CONFIG, Core, ack, get, payload as bytes, session};
use super::served::Request;
use super::session::{Admitted, Caps};

const PRINCIPALS: [u32; 3] = [0x0C21, 0x0C22, 0x0C23];
const KEYS: [[u8; 32]; 3] = [[0x71; 32], [0x72; 32], [0x73; 32]];

const LARGE: usize = 253_888;
const SMALL: usize = 1_000;
const KEY_LARGE: u8 = 1;
const KEY_SMALL: u8 = 2;
const KEY_MISSING: u8 = 3;

fn plan(peers: usize, maintain_work: usize) -> OwnerConfig {
    let planned = OwnerConfig {
        request_slots: 8,
        peer_requests: 4,
        maintain_work,
        ..OWNER
    };
    if peers == 2 {
        return planned;
    }
    OwnerConfig {
        peer_requests: 2,
        put: PutConfig {
            peer_puts: 0,
            ..planned.put
        },
        ..planned
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Frame {
    turn: u64,
    peer: u16,
    bytes: u64,
}

#[derive(Default)]
pub(super) struct Wire {
    pub(super) exceeded: Cell<Option<u64>>,
    turn: Cell<u64>,
    frames: RefCell<Vec<Frame>>,
}

pub(super) struct Counted<'a> {
    pub(super) mux: Mux<'a>,
    pub(super) wire: Rc<Wire>,
}

impl<'a> Datagrams<'a> for Counted<'a> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        self.mux.receive(pool, into, meta)
    }

    fn rx_ring(&self) -> u32 {
        self.mux.rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        self.mux.rx_drawn()
    }

    fn reclaim(&mut self) {
        self.mux.reclaim();
    }

    fn recovered(&self) -> bool {
        self.mux.recovered()
    }

    fn egress_exceeded(&mut self) -> Option<u64> {
        self.wire.exceeded.get()
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        let taken = self.mux.send(batch)?;
        let turn = self.wire.turn.get();
        let mut frames = self.wire.frames.borrow_mut();
        frames.extend(batch[..taken].iter().map(|datagram| Frame {
            turn,
            peer: datagram.peer.0,
            bytes: (FRAME_OVERHEAD + datagram.len()) as u64,
        }));
        Ok(taken)
    }
}

#[derive(Clone, Copy)]
struct Load {
    lanes: [u32; 3],
    smalls: [u32; 3],
    misses: bool,
    shaped: bool,
    step_us: u64,
    latency: u64,
    rest: u64,
    turns: u64,
}

#[derive(Debug, Default)]
struct Seen {
    hits: [Vec<u64>; 3],
    misses: [Vec<u64>; 3],
    large: [u64; 3],
    frames: Vec<Frame>,
    rate: u64,
    start: u64,
}

#[derive(Clone, Copy)]
struct Small {
    id: RequestId,
    since: u64,
    missing: bool,
}

struct Peer<'m> {
    client: Client<'m, LinkEnd<'m>>,
    large: Vec<Option<RequestId>>,
    small: Vec<Option<Small>>,
    asked: u64,
    resting: u64,
}

impl Peer<'_> {
    fn apply(&mut self, at: usize, load: &Load, turn: u64, seen: &mut Seen) {
        let now = turn * load.step_us;
        for lane in &mut self.large {
            if let Some(id) = *lane {
                while self.client.take(id).is_some() {}
                if let Some(outcome) = self.client.outcome(id) {
                    assert_eq!(outcome, Outcome::Complete, "a large read of peer {at}");
                    assert!(self.client.retire(id));
                    seen.large[at] += 1;
                    *lane = None;
                }
            }
            if lane.is_none() {
                *lane = (self.client)
                    .get(key(KEY_LARGE), 0, 1 << 20, now, 30_000_000)
                    .ok();
            }
        }
        for lane in &mut self.small {
            if let Some(small) = *lane {
                while self.client.take(small.id).is_some() {}
                if let Some(outcome) = self.client.outcome(small.id) {
                    let (expected, took) = if small.missing {
                        (Outcome::Missing, &mut seen.misses[at])
                    } else {
                        (Outcome::Complete, &mut seen.hits[at])
                    };
                    assert_eq!(outcome, expected, "a small read of peer {at}");
                    assert!(self.client.retire(small.id));
                    took.push(turn - small.since);
                    self.resting = turn + load.rest * (1 + self.asked % 5);
                    *lane = None;
                }
            }
            if lane.is_none() && turn >= self.resting {
                let missing = load.misses && self.asked % 3 == 2;
                let name = if missing { KEY_MISSING } else { KEY_SMALL };
                if let Ok(id) = self.client.get(key(name), 0, 1 << 20, now, 30_000_000) {
                    self.asked += 1;
                    *lane = Some(Small {
                        id,
                        since: turn,
                        missing,
                    });
                }
            }
        }
    }
}

type Served<'s, 'a, 'm> = Owner<'s, 'a, 'm, TestPlatform, SimDisk, Counted<'a>>;

fn turn_all<'m>(
    peers: &mut [Peer<'m>],
    owner: &mut Served<'_, '_, '_>,
    control: &SimControl,
    nets: &[Rc<RefCell<Net<'_>>>],
    (turn, step_us, latency): (u64, u64, u64),
) {
    let now = turn * step_us;
    let mut advances: Vec<_> = nets
        .iter()
        .map(|net| move || net.borrow_mut().advance(turn))
        .collect();
    let mut polls: Vec<_> = peers
        .iter_mut()
        .map(|peer| {
            move || {
                let _ = peer.client.poll(now);
            }
        })
        .collect();
    let mut tick = || {
        control.advance_to(turn);
        control.tick(64);
    };
    let mut serve = || {
        owner.poll(now);
        if latency > 0 {
            for held in control.held() {
                if !held.moved && !held.posted {
                    let _ = control.try_delay(held.token, turn + latency);
                }
            }
        }
    };
    let mut acts = Vec::new();
    push_each(&mut acts, Actor::Link, &mut advances);
    push_each(&mut acts, Actor::Client, &mut polls);
    acts.push(Act::new(Actor::Disk(0), &mut tick));
    acts.push(Act::new(Actor::Owner(0), &mut serve));
    round(&mut acts);
}

fn run(load: Load) -> Seen {
    let shape = AttachShape {
        write_join: 262_144,
        ..AttachShape::EBS
    };
    let storage = storage_of_extents(shape);
    let count = if load.lanes[2] + load.smalls[2] > 0 {
        3
    } else {
        2
    };
    let config = plan(count, storage.maintain_minimum());
    let fills: usize = storage
        .index_geometry()
        .map_or(0, |index| index.fills().iter().sum());
    let receive_buffers = (2 * storage.fill_capacity()).max(fills + 1).max(4) as u32;
    let buffers = pools_on(
        TestPlatform::heap(4096),
        (2 * config.request_slots, shape.buffer_bytes),
        (receive_buffers, shape.buffer_bytes),
        maintenance_len(),
    );
    let mut device = Device::shaped(&storage, &buffers, shape);
    publish(
        &storage,
        &mut device,
        &key(KEY_LARGE),
        0,
        &payload(LARGE, 11),
    );
    publish(
        &storage,
        &mut device,
        &key(KEY_SMALL),
        0,
        &payload(SMALL, 12),
    );
    let Device { volume, control } = device;
    let receive = pool();
    let pools = [pool(), pool(), pool()];
    let releases = [(); 3].map(|()| Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap());
    let entries = [0, 1, 2].map(|peer| KeyEntry {
        principal: PRINCIPALS[peer],
        key: &KEYS[peer],
    });
    let wire = Rc::new(Wire::default());
    let (mut owner_ends, mut nets, mut peers) = (Vec::new(), Vec::new(), Vec::new());
    for peer in 0..count {
        let (client_end, owner_end, net) =
            network(64, 8400, 40 + peer as u64, [Faults::default(); 2]);
        let client_config = ClientConfig {
            principal: PRINCIPALS[peer],
            ..super::owner_tests::client_config(0)
        };
        let memory = ClientMemory {
            receive: &pools[peer],
            releases: &releases[peer],
            requests: RequestTable::new(client_config.caps.slots, 1, client_config.caps.slots),
            sources: Box::default(),
            routes: super::client_tests::routes(),
        };
        let client = Client::initialize_with_nonce(
            client_config,
            memory,
            client_end,
            &[entries[peer]],
            1,
            &mut EngineBudget::new(1 << 24),
            super::auth::os_entropy,
        )
        .unwrap();
        owner_ends.push(owner_end);
        nets.push(net);
        peers.push(Peer {
            client,
            large: vec![None; load.lanes[peer] as usize],
            small: vec![None; load.smalls[peer] as usize],
            asked: 0,
            resting: 0,
        });
    }
    let cache = storage.issue_cache().unwrap();
    let registration = cache.register().unwrap();
    let transport = Counted {
        mux: Mux::new(owner_ends),
        wire: Rc::clone(&wire),
    };
    let keys = Keys {
        principals: &PRINCIPALS[..count],
        entries: &entries[..count],
        epoch: 1,
        put: &[],
    };
    let bundle = Bundle {
        cache,
        registration,
        volume,
    };
    let mut owner = Owner::start(
        config,
        bundle,
        keys,
        transport,
        &receive,
        &mut EngineBudget::new(1 << 26),
    )
    .map_err(|refused| refused.error)
    .unwrap();
    for peer in &mut peers {
        peer.client.session(0);
    }
    let idle = 3 * Shaper::CONTROL_US / load.step_us;
    for turn in 0..idle {
        if load.shaped {
            let reported = match turn * load.step_us / (Shaper::CONTROL_US / 2) {
                0..=2 => Some(0),
                3 | 4 => Some(1),
                _ => None,
            };
            wire.exceeded.set(reported);
        }
        wire.turn.set(turn);
        turn_all(
            &mut peers,
            &mut owner,
            &control,
            &nets,
            (turn, load.step_us, 0),
        );
    }
    let active = |peer: &Peer<'_>| peer.client.state() == SessionState::Active;
    assert!(peers.iter().all(active), "every session opened");
    wire.exceeded.set(None);
    wire.frames.borrow_mut().clear();
    let mut seen = Seen {
        start: idle,
        ..Seen::default()
    };
    for turn in idle..idle + load.turns {
        for (at, peer) in peers.iter_mut().enumerate() {
            peer.apply(at, &load, turn, &mut seen);
        }
        wire.turn.set(turn);
        let clock = (turn, load.step_us, load.latency);
        turn_all(&mut peers, &mut owner, &control, &nets, clock);
    }
    seen.rate = owner.serve_report().shaped_bytes_per_s;
    seen.frames = wire.frames.take();
    seen
}

fn percentile(values: &[u64], percent: usize) -> u64 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    sorted[(sorted.len() * percent).div_ceil(100) - 1]
}

const FULL: u64 = 8_426;
const STEP_US: u64 = 10;
const REFILL: u64 = Shaper::FLOOR / 1_000_000;
const SEND_TURNS: u64 = FULL.div_ceil(REFILL * STEP_US) + 1;

const DEVICE: Load = Load {
    lanes: [0; 3],
    smalls: [1, 0, 0],
    misses: true,
    shaped: true,
    step_us: STEP_US,
    latency: 100,
    rest: 7,
    turns: 40_000,
};

const FLOOD: Load = Load {
    lanes: [0, 4, 0],
    smalls: [4, 0, 0],
    misses: false,
    shaped: true,
    step_us: 1,
    latency: 0,
    rest: 0,
    turns: 40_000,
};

fn full_frames(seen: &Seen, peers: &[u16]) -> u64 {
    let full = |frame: &&Frame| frame.bytes == FULL && peers.contains(&frame.peer);
    seen.frames.iter().filter(full).count() as u64
}

fn late(beside: &Seen, alone: &Seen) -> (u64, u64) {
    let quiet = |took: &[u64]| {
        assert!(took.len() >= 100, "{} reads alone", took.len());
        assert!(took.iter().all(|&turns| turns == took[0]), "{took:?}");
        took[0]
    };
    let (hit, miss) = (quiet(&alone.hits[0]), quiet(&alone.misses[0]));
    assert!(beside.hits[0].len() >= 100 && beside.misses[0].len() >= 100);
    (
        percentile(&beside.hits[0], 99) - hit,
        percentile(&beside.misses[0], 99) - miss,
    )
}

fn small_reads_wait_no_round(lanes: [u32; 3], peers: &[u16]) {
    let alone = run(DEVICE);
    let beside = run(Load { lanes, ..DEVICE });
    assert_eq!((alone.rate, beside.rate), (Shaper::FLOOR, Shaper::FLOOR));
    let admitted = DEVICE.turns * REFILL * STEP_US;
    let large = full_frames(&beside, peers) * FULL;
    assert!(
        2 * large >= admitted,
        "the large reads sent {large} of the {admitted} bytes the floor admits"
    );
    let (hit, miss) = late(&beside, &alone);
    assert!(
        hit <= 2 * SEND_TURNS && miss <= SEND_TURNS,
        "at the 99th a hit comes {hit} turns late and a miss {miss}"
    );
}

#[test]
fn a_small_read_beside_four_large_reads_waits_no_round_under_a_shaped_egress() {
    small_reads_wait_no_round([0, 4, 0], &[1]);
}

#[test]
fn a_small_read_beside_two_peers_large_reads_waits_no_round_under_a_shaped_egress() {
    small_reads_wait_no_round([0, 2, 2], &[1, 2]);
}

#[test]
fn a_flood_of_small_reads_leaves_the_large_reads_two_fifths_of_a_shaped_egress() {
    let seen = run(FLOOD);
    assert_eq!(seen.rate, Shaper::FLOOR);
    let admitted = FLOOD.turns * REFILL * FLOOD.step_us;
    let full = full_frames(&seen, &[1]);
    let small = seen.hits[0].len() as u64;
    assert!(
        5 * full * FULL >= 2 * admitted,
        "the large reads sent {full} full frames of the {admitted} bytes the floor admits"
    );
    assert!(
        small >= full,
        "{small} small reads beside {full} frames of the large reads"
    );
}

#[test]
fn two_peers_floods_of_small_reads_share_the_pass_beside_a_third_peers_large_reads() {
    let seen = run(Load {
        lanes: [0, 0, 2],
        smalls: [2, 2, 0],
        ..FLOOD
    });
    assert_eq!(seen.rate, Shaper::FLOOR);
    let (first, second) = (seen.hits[0].len() as u64, seen.hits[1].len() as u64);
    let full = full_frames(&seen, &[2]);
    assert!(
        first + second >= full,
        "{first} and {second} small reads beside {full} frames of the large reads"
    );
    assert!(
        5 * first.min(second) >= 2 * (first + second),
        "the peers completed {first} and {second} small reads"
    );
}

#[test]
fn an_unshaped_owner_sends_a_small_read_in_its_table_slots_turn() {
    let seen = run(Load {
        lanes: [1, 0, 0],
        smalls: [0, 1, 0],
        misses: false,
        shaped: false,
        rest: 0,
        turns: DEVICE.latency + 1,
        ..DEVICE
    });
    assert_eq!(seen.rate, Shaper::UNSHAPED);
    let answered = seen.start + DEVICE.latency;
    let batch: Vec<(u16, u64)> = (seen.frames.iter())
        .filter(|frame| frame.turn == answered)
        .map(|frame| (frame.peer, frame.bytes))
        .collect();
    let header = FULL - 8_192;
    let mut expected = vec![(0, FULL); 4];
    expected.push((1, header + SMALL as u64));
    assert_eq!(batch, expected);
}

type Chunk = Box<[u8]>;
type Sent = (u16, Kind, u32);

const AT: u64 = Shaper::CONTROL_US;

fn shaped() -> Core<Chunk> {
    let table = RequestTable::<Request<Chunk>>::new(8, 2, 8);
    let mut core = Core::new(CONFIG, table, 2, 128, 0, 4, &mut EngineBudget::new(1 << 20)).unwrap();
    core.control(0, Some(0));
    core.control(AT, Some(1));
    assert_eq!(core.report().shaped_bytes_per_s, Shaper::FLOOR);
    core
}

struct Read {
    peer: Admitted,
    get: Header,
    manifest: Manifest,
    id: RequestId,
}

fn reading(core: &mut Core<Chunk>, (peer, slot): (u16, u16), (len, grant): (usize, u32)) -> Read {
    let peer = Admitted {
        peer: PeerId(peer),
        ..session(20)
    };
    let get = get(slot, 0, grant);
    let GetOutcome::Read { id, .. } = core.get(peer, &get, AT) else {
        panic!("a new request");
    };
    core.read_started(id);
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: len as u32,
    };
    if len > 0 {
        assert!(core.chunk(id, manifest, 0..len as u64, bytes(len).into(), &[], AT));
    }
    core.read_done(id, ReadEnd::Complete(manifest), AT);
    Read {
        peer,
        get,
        manifest,
        id,
    }
}

fn receipt(core: &mut Core<Chunk>, read: &Read, (base, grant): (u32, u32)) {
    core.ack(read.peer, &ack(&read.get, &read.manifest, base, grant), AT);
}

fn sent(core: &mut Core<Chunk>, now_us: u64) -> Vec<Sent> {
    taken(core, now_us, usize::MAX)
}

fn taken(core: &mut Core<Chunk>, now_us: u64, most: usize) -> Vec<Sent> {
    let mut frames = Vec::new();
    core.poll(now_us, 64, |out| {
        let batch = out.take(most);
        frames.extend(batch.map(|frame| (frame.peer.0, frame.header.kind, frame.header.index)));
        frames.len()
    });
    core.check_indexes();
    frames
}

fn data(peer: u16, fragments: std::ops::Range<u32>) -> impl Iterator<Item = Sent> {
    fragments.map(move |index| (peer, Kind::Data, index))
}

#[test]
fn every_frame_of_a_one_fragment_read_goes_ahead_and_so_does_a_last_fragment_with_fewer_left() {
    let mut core = shaped();
    let two = reading(&mut core, (1, 1), (8_192 + 100, 1));
    assert_eq!(sent(&mut core, AT), [(1, Kind::Data, 0)]);
    let long = reading(&mut core, (0, 1), (20 * 8_192, 20));
    let first: Vec<Sent> = data(0, 0..14).collect();
    assert_eq!(sent(&mut core, AT), first);
    receipt(&mut core, &two, (1, 2));
    assert_eq!(
        sent(&mut core, AT),
        [(1, Kind::Data, 1)],
        "one fragment left against the longer read's six"
    );
    let small = reading(&mut core, (1, 2), (SMALL, 1));
    assert_eq!(sent(&mut core, AT), [(1, Kind::Data, 0)]);
    assert_eq!(core.get(small.peer, &small.get, AT), GetOutcome::Duplicate);
    assert_eq!(sent(&mut core, AT), [(1, Kind::Data, 0)]);
    receipt(&mut core, &small, (1, 1));
    assert!(core.is_ended(small.id) && !core.is_ended(long.id));
    assert_eq!(sent(&mut core, AT), []);
    assert_eq!(
        sent(&mut core, AT + 33),
        [(0, Kind::Data, 14), (0, Kind::Data, 15)]
    );
}

#[test]
fn a_miss_and_an_empty_object_go_ahead_of_a_longer_read() {
    let mut core = shaped();
    reading(&mut core, (0, 1), (20 * 8_192, 20));
    assert_eq!(sent(&mut core, AT).len(), 15);
    let empty = reading(&mut core, (1, 1), (0, 0));
    assert_eq!(sent(&mut core, AT), [(1, Kind::Data, 0)]);
    receipt(&mut core, &empty, (0, 0));
    assert!(
        sent(&mut core, AT).is_empty(),
        "the receipt ends the empty object's request"
    );
    let miss = Admitted {
        peer: PeerId(1),
        ..session(20)
    };
    let GetOutcome::Read { id, .. } = core.get(miss, &get(2, 0, 1), AT) else {
        panic!("a new request");
    };
    core.read_refused(id, Status::Missing, AT);
    let errors = sent(&mut core, AT);
    assert_eq!(errors.len(), 1);
    assert_eq!((errors[0].0, errors[0].1), (1, Kind::Error));
}

/// The pass stages eight frames from ready short requests between consecutive data-round frames for a longer read.
#[test]
fn the_pass_stages_eight_frames_between_two_frames_of_a_longer_read() {
    let mut core = shaped();
    reading(&mut core, (0, 1), (20 * 8_192, 20));
    assert_eq!(sent(&mut core, AT).len(), 15);
    let smalls = [1, 2, 3, 4, 5, 6, 7].map(|slot| reading(&mut core, (1, slot), (100, 1)));
    assert_eq!(sent(&mut core, AT), [(1, Kind::Data, 0); 7]);
    for small in &smalls[..2] {
        assert_eq!(core.get(small.peer, &small.get, AT), GetOutcome::Duplicate);
    }
    assert_eq!(sent(&mut core, AT), [(1, Kind::Data, 0)]);
    assert_eq!(sent(&mut core, AT), []);
    assert_eq!(sent(&mut core, AT + 13), [(0, Kind::Data, 15)]);
    assert_eq!(sent(&mut core, AT + 16), [(1, Kind::Data, 0)]);
}

/// An unsent pass frame returns to its request. The data round resumes at the request the shaper refused, which has as few fragments left as the other longer read.
#[test]
fn an_unsent_frame_of_the_pass_leaves_the_round_at_the_request_the_shaper_refused() {
    let mut core = shaped();
    let first = reading(&mut core, (0, 1), (21 * 8_192, 8));
    reading(&mut core, (1, 1), (20 * 8_192, 20));
    assert_eq!(sent(&mut core, AT).len(), 15);
    receipt(&mut core, &first, (8, 16));
    reading(&mut core, (1, 2), (SMALL, 1));
    let unsent = core.poll(AT, 64, |frames| {
        frames.count();
        0
    });
    assert_eq!(unsent, 0);
    assert_eq!(
        sent(&mut core, AT + 12),
        [(1, Kind::Data, 0), (1, Kind::Data, 7)]
    );
}

/// When the transport takes two frames per batch and a one-fragment read is ready every poll, the data round stages the longer read's unsent frame first in the next poll.
#[test]
fn a_longer_read_keeps_its_turn_where_the_transport_takes_two_frames_of_each_batch() {
    let mut core = shaped();
    reading(&mut core, (0, 1), (20 * 8_192, 20));
    assert_eq!(
        taken(&mut core, AT, 2),
        [(0, Kind::Data, 0), (0, Kind::Data, 1)]
    );
    let small = reading(&mut core, (1, 1), (SMALL, 1));
    let mut frames = Vec::new();
    for poll in 1..=9 {
        assert_eq!(core.get(small.peer, &small.get, AT), GetOutcome::Duplicate);
        frames.extend(taken(&mut core, AT + 40 * poll, 2));
    }
    let expected: Vec<Sent> = data(0, 2..11)
        .flat_map(|longer| [longer, (1, Kind::Data, 0)])
        .collect();
    assert_eq!(
        frames, expected,
        "each poll's two frames: the longer read's next fragment, then the short read's"
    );
}

#[test]
fn with_no_longer_read_ready_one_fragment_reads_stage_in_the_rounds_order() {
    let mut core = shaped();
    let waiting = Admitted {
        peer: PeerId(1),
        ..session(20)
    };
    let GetOutcome::Read { id, .. } = core.get(waiting, &get(1, 0, 1), AT) else {
        panic!("a new request");
    };
    core.read_started(id);
    let long = reading(&mut core, (0, 1), (20 * 8_192, 20));
    assert_eq!(sent(&mut core, AT).len(), 15);
    let cancel = Header {
        kind: Kind::Cancel,
        status: Status::Cancelled as u16,
        ..long.get
    };
    core.cancel(long.peer, &cancel, AT);
    assert_eq!(core.release_drained(|_| true), 1);
    reading(&mut core, (0, 2), (8_192, 1));
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: 8_192,
    };
    assert!(core.chunk(id, manifest, 0..8_192, bytes(8_192).into(), &[], AT));
    assert_eq!(
        sent(&mut core, AT + 25),
        [(0, Kind::Data, 0), (1, Kind::Data, 0)]
    );
}

/// A longer read that has sent fifteen of its forty fragments, the round's cursor at it inside a visit.
fn longer(core: &mut Core<Chunk>) {
    reading(core, (0, 1), (40 * 8_192, 20));
    assert_eq!(sent(core, AT).len(), 15);
}

/// Behind the pass, the round stages [`FEWER_AHEAD`] frames for the read with twelve fragments left ahead of the next frame of the read at its cursor, which has twenty-five left. A round that knows no bound sends all twelve ahead, and a round in table-slot order sends none ahead.
#[test]
fn a_read_with_fewer_fragments_left_goes_eight_frames_ahead_of_the_cursors_read_behind_the_pass() {
    let mut core = shaped();
    longer(&mut core);
    reading(&mut core, (1, 1), (12 * 8_192, 12));
    for slot in [2, 3] {
        reading(&mut core, (0, slot), (100, 1));
    }
    let ahead = u32::from(FEWER_AHEAD);
    let expected: Vec<Sent> = [(0, Kind::Data, 0); 2]
        .into_iter()
        .chain(data(1, 0..ahead))
        .chain([(0, Kind::Data, 15)])
        .chain(data(1, ahead..12))
        .collect();
    assert_eq!(sent(&mut core, AT + 400)[..expected.len()], expected);
}

/// In one poll with bytes for fifteen frames, the frames that go ahead stand behind each frame of a visit: the first fragment of the read of forty, eight of the read of twelve, the second of the forty, the last four of the twelve, the third of the forty. A round that looks only between visits sends the forty's first eight fragments first.
#[test]
fn the_frames_that_go_ahead_stand_behind_each_frame_of_a_visit_in_one_poll() {
    let mut core = shaped();
    reading(&mut core, (0, 1), (40 * 8_192, 20));
    reading(&mut core, (1, 1), (12 * 8_192, 12));
    let ahead = u32::from(FEWER_AHEAD);
    let expected: Vec<Sent> = data(0, 0..1)
        .chain(data(1, 0..ahead))
        .chain(data(0, 1..2))
        .chain(data(1, ahead..12))
        .chain(data(0, 2..3))
        .collect();
    assert_eq!(sent(&mut core, AT), expected);
}

/// Eight frames of one-fragment reads spend the pass's count, and a ninth waits for the frame that renews it. That frame is the next of the read at the round's cursor: no frame of the read with fewer fragments left stands ahead of it.
#[test]
fn no_frame_goes_ahead_for_a_read_with_fewer_fragments_left_while_the_pass_has_spent_its_count() {
    let mut core = shaped();
    longer(&mut core);
    let smalls = [2, 3, 4, 5, 6, 7].map(|slot| reading(&mut core, (0, slot), (100, 1)));
    assert_eq!(sent(&mut core, AT), [(0, Kind::Data, 0); 6]);
    for small in &smalls[..2] {
        assert_eq!(core.get(small.peer, &small.get, AT), GetOutcome::Duplicate);
    }
    assert_eq!(sent(&mut core, AT), [(0, Kind::Data, 0); 2]);
    let waiting = &smalls[2];
    assert_eq!(
        core.get(waiting.peer, &waiting.get, AT),
        GetOutcome::Duplicate
    );
    reading(&mut core, (1, 1), (12 * 8_192, 12));
    let frames = sent(&mut core, AT + 400);
    assert_eq!(frames[..2], [(0, Kind::Data, 15), (0, Kind::Data, 0)]);
    let fewer: Vec<Sent> = data(1, 0..12).collect();
    assert_eq!(frames[2..14], fewer);
}

/// The send takes one of three frames staged ahead for the read with fewer fragments left. The other two return as frames of the round do: they stage first in the next poll, the round goes on with that read's visit to its eighth frame, and the read's last four fragments go ahead of the sixteenth of the read the cursor then stands at.
#[test]
fn an_unsent_frame_that_went_ahead_stages_first_in_the_next_poll() {
    let mut core = shaped();
    longer(&mut core);
    reading(&mut core, (1, 1), (12 * 8_192, 12));
    assert_eq!(taken(&mut core, AT + 51, 1), [(1, Kind::Data, 0)]);
    assert_eq!(
        sent(&mut core, AT + 51),
        [(1, Kind::Data, 1), (1, Kind::Data, 2)]
    );
    let next: Vec<Sent> = (1..=10)
        .flat_map(|step| sent(&mut core, AT + 51 + 17 * step))
        .collect();
    let expected: Vec<Sent> = data(1, 3..12).chain([(0, Kind::Data, 15)]).collect();
    assert_eq!(next, expected);
}

/// An unshaped core stages no frame ahead: three reads leave in table-slot order, eight frames a visit, though the third has two fragments left where the second has twenty.
#[test]
fn an_unshaped_core_stages_no_frame_ahead_for_a_read_with_fewer_fragments_left() {
    let table = RequestTable::<Request<Chunk>>::new(8, 2, 8);
    let mut core = Core::new(CONFIG, table, 2, 128, 0, 4, &mut EngineBudget::new(1 << 20)).unwrap();
    assert_eq!(core.report().shaped_bytes_per_s, Shaper::UNSHAPED);
    reading(&mut core, (0, 1), (20 * 8_192, 20));
    reading(&mut core, (1, 1), (20 * 8_192, 20));
    reading(&mut core, (0, 2), (2 * 8_192, 2));
    let frames = sent(&mut core, AT);
    let expected: Vec<Sent> = data(0, 0..8)
        .chain(data(1, 0..8))
        .chain(data(0, 0..2))
        .collect();
    assert_eq!(frames[..18], expected);
}
