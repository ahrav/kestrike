//! Schedules whose owner transmits through the burst logic on a mock port, so
//! the owner's transmit custody is the device's: a chain the mock accepted stays
//! off its pools' free stacks until the device returns it or a proven stop ends
//! it, and the client at the other end sees only the bytes the device accepted.
//! The bridge carries each client datagram into the mock port as an arriving
//! frame and each chain the device accepted toward the client; a chain the
//! device kept uncertain reaches no one. The schedules hold the
//! owner's NIC returns and write terminals and the client's NIC returns
//! independently, then observe the outcomes and the source, extent, buffer and
//! request ledgers.

use std::cell::RefCell;
use std::rc::Rc;

use spdk_sys as sys;

use crate::instrument::charged;
use crate::native::mock::{self, Forged, MockPort, arrive_on, chain_bytes, inbound, iova};
use crate::native::{Burst, Link, OpsState, Role, Station, Wire};
use crate::storage::owner_fixture::{
    Device, Shape, SimControl, SimDisk, TestPlatform, last_read, publish,
    sequence_storage_with_body, storage, write_tokens,
};
use crate::storage::{
    BufferArena, BufferConfig, Crc32c, EngineBudget, HugepageSize, NodeMask, PacketLayout,
    PoolKind, PoolSpec, RawPartition, Storage,
};

use super::FRAME_OVERHEAD;
use super::client::{Client, SessionState};
use super::fetch::Releases;
use super::frame::{Kind, parse};
use super::geometry::FRAGMENT_LEN;
use super::link::{Faults, LinkEnd, Net, network};
use super::owner::{Bundle, Keys, Owner, OwnerConfig};
use super::owner_tests::{OWNER, PRINCIPALS, collect, entries, key, payload, sourced_client};
use super::packet::PacketPool;
use super::requests::{RequestCensus, RequestId};
use super::upload::UploadOutcome;
use crate::sim::round::{Act, Actor, round};

/// The owner's station, with four ports.
pub(super) const LOCAL: Station = Station {
    mac: [2, 0, 0, 0, 0, 1],
    ip: [10, 0, 0, 1],
    port: 7000,
    ports: 4,
};
/// The client's station, the wire's first peer.
pub(super) const PEER: Station = Station {
    mac: [2, 0, 0, 0, 0, 2],
    ip: [10, 0, 0, 2],
    port: 9000,
    ports: 1,
};
/// A second station, at which no client stands. A schedule whose owner names it hands the owner its datagrams with
/// [`Composed::arrive_from`] and reads the owner's answers to it among the tapped chains.
pub(super) const SECOND: Station = Station {
    mac: [2, 0, 0, 0, 0, 3],
    ip: [10, 0, 0, 3],
    port: 9100,
    ports: 1,
};
/// The client's station and the second one, the peers of an owner that serves two principals.
pub(super) const PAIR: [Station; 2] = [PEER, SECOND];
/// `EIGHT` models an owner with eight source ports.
const EIGHT: Station = Station { ports: 8, ..LOCAL };

/// Buffers of the read-response and packet header pools.
const COUNT: u32 = 8;

/// A leaked heap arena serving both the storage side (read-response sources,
/// receive-write and maintenance buffers) and the burst logic (packet header
/// and receive buffers), so the owner's reply chunks are the sources the
/// payload pool names.
fn composite_arena() -> &'static BufferArena<TestPlatform> {
    let pools = [
        PoolSpec {
            kind: PoolKind::ReadResponse,
            count: COUNT,
            buffer_len: 16384,
        },
        PoolSpec {
            kind: PoolKind::ReceiveWrite,
            count: 4,
            buffer_len: 16384,
        },
        PoolSpec {
            kind: PoolKind::Maintenance,
            count: 1,
            buffer_len: 4096,
        },
        PoolSpec {
            kind: PoolKind::PacketReceive,
            count: 32,
            buffer_len: 16384,
        },
        PoolSpec {
            kind: PoolKind::PacketHeader,
            count: COUNT,
            buffer_len: 4096,
        },
    ];
    let config = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &pools,
    }
    .validate()
    .unwrap();
    let arena = BufferArena::initialize(
        &config,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .unwrap();
    let arena = Box::leak(Box::new(arena));
    arena.backing().base().as_ptr().expose_provenance();
    arena
}

/// A hold armed on a later read: the last read seen, the new reads still to
/// let pass before holding one, and the read held.
struct ReadHold {
    seen: Option<crate::storage::CommandToken>,
    pass: usize,
    held: Option<crate::storage::CommandToken>,
}

type BurstOwner<'s> = Owner<'s, 'static, 'static, TestPlatform, SimDisk, Burst<'static, MockPort>>;

type Lose = Box<dyn FnMut(&[u8]) -> bool>;

struct Flows {
    delay: [u64; 8],
    lose: Lose,
    flying: Vec<(u64, Vec<u8>)>,
    lost: u64,
}

impl Flows {
    fn delayed(delay: [u64; 8]) -> Self {
        Self {
            delay,
            lose: Box::new(|_| false),
            flying: Vec::new(),
            lost: 0,
        }
    }

    fn leave(&mut self, turn: u64, chain: &[u8]) {
        if (self.lose)(chain) {
            self.lost += 1;
            return;
        }
        let offset = u16::from_be_bytes([chain[34], chain[35]]) - LOCAL.port;
        let lands = turn + self.delay[usize::from(offset) % 8];
        self.flying.push((lands, chain.to_vec()));
    }

    fn land(&mut self, turn: u64) -> Vec<Vec<u8>> {
        let flying = std::mem::take(&mut self.flying);
        let (mut landed, flying): (Vec<_>, Vec<_>) =
            flying.into_iter().partition(|(lands, _)| *lands <= turn);
        self.flying = flying;
        landed.sort_by_key(|(lands, _)| *lands);
        landed.into_iter().map(|(_, chain)| chain).collect()
    }
}

/// The composed endpoint: an owner transmitting through the burst logic on a
/// mock port, a client across a simulated link, and the bridge carrying
/// datagrams between them; `turn` counts completed turns, each 100 µs of
/// clock for the client and the owner.
pub(super) struct Composed<'s> {
    pub(super) owner: BurstOwner<'s>,
    pub(super) control: SimControl,
    pub(super) client: Client<'static, LinkEnd<'static>>,
    pub(super) net: Rc<RefCell<Net<'static>>>,
    /// The owner's end of the simulated link, through which the bridge takes
    /// the client's datagrams as a receiver does, so the link keeps the
    /// client's device references as it would for a delivered datagram.
    link: LinkEnd<'static>,
    // leases the bridge receives the client's datagrams into
    bridge_pool: &'static PacketPool<'static>,
    pub(super) arena: &'static BufferArena<TestPlatform>,
    // receive pool state and layout the bridge builds arriving mbufs on
    receive_ops: &'static OpsState,
    layout: PacketLayout,
    /// Chains the bridge carried to the client.
    pub(super) carried: u64,
    pub(super) turn: u64,
    /// While set, the count of storage writes before the ones to hold and
    /// the writes held so far.
    holding: Option<(usize, Vec<crate::storage::CommandToken>)>,
    /// While set, the last read seen, the reads still to let pass and the
    /// read held since the arm.
    read_hold: Option<ReadHold>,
    /// While set, the chains the device accepted since the arm, toward the
    /// client or toward another station, each whole: its wire headers and,
    /// behind them, its datagram.
    tapped: Option<Vec<Vec<u8>>>,
    /// With `flows` enabled, `outbound` carries client-bound frames when they land.
    flows: Option<Flows>,
    /// What building the wire, the burst logic and the owner, in that order,
    /// charged to the one engine budget and allocated on the heap.
    pub(super) charges: [(usize, usize); 3],
}

/// Starts the composed endpoint over `storage` with `objects` published and
/// the mock port configured by `port`, and opens the client's session.
pub(super) fn composed<'s>(
    storage: &'s Storage<TestPlatform>,
    objects: &[([u8; 32], usize, &[u8])],
    port: impl FnOnce(&mut MockPort),
) -> Composed<'s> {
    composed_among(storage, objects, port, std::slice::from_ref(&PEER))
}

/// [`composed`] over an owner whose wire and keys name `peers` in their
/// order, the first of them [`PEER`], the client's station: peer `n` is
/// principal `n` of the owner fixture's.
pub(super) fn composed_among<'s>(
    storage: &'s Storage<TestPlatform>,
    objects: &[([u8; 32], usize, &[u8])],
    port: impl FnOnce(&mut MockPort),
    peers: &'static [Station],
) -> Composed<'s> {
    composed_at((LOCAL, COUNT), storage, objects, port, peers)
}

/// [`composed_among`] over an owner at `local` whose port has `descriptors` payload descriptors.
fn composed_at<'s>(
    (local, descriptors): (Station, u32),
    storage: &'s Storage<TestPlatform>,
    objects: &[([u8; 32], usize, &[u8])],
    port: impl FnOnce(&mut MockPort),
    peers: &'static [Station],
) -> Composed<'s> {
    assert_eq!(peers.first(), Some(&PEER), "the client is the first peer");
    let arena = composite_arena();
    let mut device = Device::new(storage, arena);
    for (key, metadata, payload) in objects {
        publish(storage, &mut device, key, *metadata, payload);
    }
    let Device { volume, control } = device;
    let header = mock::arena_pool(arena, PoolKind::PacketHeader, Role::Header);
    let payload_pool = mock::payload_pool(arena, descriptors);
    let receive_ops = mock::arena_pool(arena, PoolKind::PacketReceive, Role::Receive);
    let receive: &'static PacketPool<'static> = Box::leak(Box::new(
        PacketPool::new(arena, PoolKind::PacketReceive, 16).unwrap(),
    ));
    // Each turn's cleanup returns every chain the device holds, as a healthy
    // device does within a turn; a schedule withholds returns explicitly.
    let mut mock_port = MockPort {
        receive: Some(receive_ops.state),
        cleanup: (0, usize::MAX),
        ..MockPort::open()
    };
    port(&mut mock_port);
    let mut budget = EngineBudget::new(1 << 26);
    let (wire, wire_charged, wire_allocated) = charged(&mut budget, |budget| {
        Wire::new(local, peers, budget).unwrap()
    });
    let translation = Box::leak(Box::new(Forged(iova, || true)));
    let watch = crate::native::mock::watch();
    let (burst, burst_charged, burst_allocated) = charged(&mut budget, |budget| {
        Burst::new(
            mock_port,
            wire,
            [header.state, payload_pool.state, receive_ops.state],
            translation,
            watch,
            8,
            budget,
        )
        .unwrap()
    });
    let cache = storage.issue_cache().unwrap();
    let registration = cache.register().unwrap();
    let keys = Keys {
        principals: &PRINCIPALS[..peers.len()],
        entries: &entries()[..peers.len()],
        epoch: 1,
        put: &PRINCIPALS[..1],
    };
    let (owner, owner_charged, owner_allocated) = charged(&mut budget, |budget| {
        Owner::start(
            OwnerConfig { batch: 8, ..OWNER },
            Bundle {
                cache,
                registration,
                volume,
            },
            keys,
            burst,
            receive,
            budget,
        )
        .map_err(|refused| refused.error)
        .unwrap()
    });
    let sourcing: &'static BufferArena<TestPlatform> =
        Box::leak(Box::new(crate::storage::owner_fixture::arena(4)));
    let pool: &'static PacketPool<'static> = Box::leak(Box::new(super::owner_tests::pool()));
    let releases: &'static Releases = Box::leak(Box::new(
        Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap(),
    ));
    let (end, link, net) = network(64, 8400, 90, [Faults::default(); 2]);
    let bridge_pool: &'static PacketPool<'static> = Box::leak(Box::new(super::owner_tests::pool()));
    let client = sourced_client(
        0,
        pool,
        releases,
        end,
        super::memory::sources(sourcing, 4, &mut EngineBudget::new(1 << 20)).unwrap(),
        super::auth::os_entropy,
    );
    let charges = [
        (wire_charged, wire_allocated),
        (burst_charged, burst_allocated),
        (owner_charged, owner_allocated),
    ];
    let mut composed = Composed {
        owner,
        control,
        client,
        net,
        link,
        bridge_pool,
        arena,
        receive_ops: receive_ops.state,
        layout: receive.layout(),
        carried: 0,
        turn: 0,
        holding: None,
        read_hold: None,
        tapped: None,
        flows: None,
        charges,
    };
    composed.client.session(0);
    composed.turns_until(5_000, |c| c.client.state() == SessionState::Active);
    assert_eq!(composed.client.state(), SessionState::Active);
    composed
}

impl Composed<'_> {
    pub(super) fn port(&mut self) -> &mut MockPort {
        self.owner.transport_mut().port_mut()
    }

    /// Carries the client's datagrams into the mock port as arriving frames,
    /// receiving them through the link as a datagram receiver does.
    fn inbound(&mut self) {
        use super::Datagrams;
        let mut datagrams = Vec::new();
        loop {
            let mut into: [Option<super::PacketLease<'_>>; 8] = Default::default();
            let mut meta = [super::Received::default(); 8];
            let count = self
                .link
                .receive(self.bridge_pool, &mut into, &mut meta)
                .unwrap();
            if count == 0 {
                break;
            }
            for lease in into.iter().take(count).flatten() {
                datagrams.push(lease.bytes().to_vec());
            }
        }
        // A device whose link is down or lost receives nothing.
        if self.owner.transport().link() != Link::Up {
            return;
        }
        for datagram in datagrams {
            self.arrive_from(&PEER, &datagram);
        }
    }

    /// Plants `datagram` in the mock port as a frame arriving from `peer`, a
    /// station of the owner's wire. A full receive ring drops the frame, as
    /// it does under an owner that stopped receiving.
    pub(super) fn arrive_from(&mut self, peer: &Station, datagram: &[u8]) {
        // A ring of `ring` descriptors holds `ring - 1` posted buffers, the
        // count the mock's restart posts.
        let posted = self.port().ring as usize - 1;
        if self.port().arriving.len() >= posted {
            return;
        }
        let (frame, meta) = inbound(&LOCAL, peer, datagram);
        let mbuf = arrive_on(
            self.receive_ops,
            self.layout,
            &frame,
            meta,
            sys::RTE_PKTMBUF_HEADROOM as u16,
        );
        self.port().arriving.push(mbuf);
    }

    /// Takes the client's datagrams off the link, as a receiver does, and drops them: a stopped device
    /// receives nothing.
    fn lose_inbound(&mut self) {
        use super::Datagrams;
        loop {
            let mut into: [Option<super::PacketLease<'_>>; 8] = Default::default();
            let mut meta = [super::Received::default(); 8];
            let count = self
                .link
                .receive(self.bridge_pool, &mut into, &mut meta)
                .unwrap();
            if count == 0 {
                break;
            }
        }
    }

    /// Turns in which the owner takes no turn, as while a recovery of its port holds its polling thread: the
    /// link advances and the client polls at each turn's time. With `carried` the client's datagrams reach the
    /// port, as at a restarted device whose start call has not returned; without it they are lost, as at a
    /// stopped device.
    pub(super) fn owner_held(&mut self, turns: u64, carried: bool) {
        for _ in 0..turns {
            self.net.borrow_mut().advance(self.turn);
            let _ = self.client.poll(self.turn * 100);
            if carried {
                self.inbound();
            } else {
                self.lose_inbound();
            }
            self.turn += 1;
        }
    }

    /// The owner's turn alone at `now_us`, the time its caller read for it: the device ticks, the owner polls,
    /// and the chains the device accepted reach the client. It counts no turn, since the client had its poll.
    pub(super) fn owner_turn_at(&mut self, now_us: u64) {
        self.control.tick(64);
        self.outbound();
        self.owner.poll(now_us);
        self.outbound();
    }

    /// Carries each chain the device accepted since the last turn toward the
    /// client, reading its bytes while the mock still holds it; the mock keeps
    /// the chain until the device returns it. A chain toward another station
    /// than the client's reaches no client, and the tap keeps it as it keeps
    /// the client's.
    pub(super) fn outbound(&mut self) {
        let accepted = self.port().take_accepted();
        let turn = self.turn;
        for head in accepted {
            let chain = chain_bytes(head);
            // The IPv4 destination stands behind the Ethernet header's 14 bytes and the IPv4 header's first 16.
            if chain[30..34] == PEER.ip {
                match &mut self.flows {
                    Some(flows) => flows.leave(turn, &chain),
                    None => self.carry(&chain),
                }
            }
            if let Some(tapped) = &mut self.tapped {
                tapped.push(chain);
            }
        }
        let landed = self.flows.as_mut().map(|flows| flows.land(turn));
        for chain in landed.into_iter().flatten() {
            self.carry(&chain);
        }
    }

    fn carry(&mut self, chain: &[u8]) {
        self.carried += 1;
        self.net.borrow_mut().inject(0, &chain[FRAME_OVERHEAD..]);
    }

    /// One turn as one controller round: the link advances, the client
    /// polls, its datagrams arrive at the mock, the device ticks, the owner
    /// polls, and the owner's new chains reach the client, in that order
    /// under the legacy schedule; a generated schedule runs the link
    /// advance first and then the order it picks. The owner's action carries
    /// the chains the device accepted before the poll as well, so a chain
    /// reaches the client before the poll's reclaim can return it.
    pub(super) fn turn(&mut self) {
        let turn = self.turn;
        let this = RefCell::new(&mut *self);
        round(&mut [
            Act::new(Actor::Link(0), &mut || {
                this.borrow().net.borrow_mut().advance(turn);
            }),
            Act::new(Actor::Client(0), &mut || {
                let _ = this.borrow_mut().client.poll(turn * 100);
            }),
            Act::new(Actor::Harness(0), &mut || this.borrow_mut().inbound()),
            Act::new(Actor::Disk(0), &mut || this.borrow().control.tick(64)),
            Act::new(Actor::Owner(0), &mut || {
                let mut this = this.borrow_mut();
                this.outbound();
                this.owner.poll(turn * 100);
                this.hold_new_writes();
                this.hold_new_read();
            }),
            Act::new(Actor::Harness(1), &mut || this.borrow_mut().outbound()),
        ]);
        self.turn += 1;
    }

    pub(super) fn turns(&mut self, turns: u64) {
        for _ in 0..turns {
            self.turn();
        }
    }

    /// Runs turns until `done` holds, at most `limit`; returns whether `done`
    /// holds after the last check.
    pub(super) fn turns_until(&mut self, limit: u64, done: impl Fn(&Self) -> bool) -> bool {
        for _ in 0..limit {
            if done(self) {
                return true;
            }
            self.turn();
        }
        done(self)
    }

    /// Holds each storage write past the holding mark that is not held yet.
    /// The owner's action calls it right after its poll, so a write the poll
    /// submits is held before any device tick can run it.
    fn hold_new_writes(&mut self) {
        let Some((from, held)) = &mut self.holding else {
            return;
        };
        for token in write_tokens(&self.control)
            .into_iter()
            .skip(*from + held.len())
        {
            self.control.hold(token);
            held.push(token);
        }
    }

    /// Arms a hold on the read the owner submits after letting `pass` new
    /// reads run; the owner's action holds it right after the poll that
    /// submits it, before any device tick can run it. The fixture's storage
    /// reads one command at a time, so each poll submits at most one read
    /// and the last read submitted identifies it.
    pub(super) fn arm_read_hold(&mut self, pass: usize) {
        self.read_hold = Some(ReadHold {
            seen: last_read(&self.control),
            pass,
            held: None,
        });
    }

    /// Counts one new read against the armed hold, letting it run while
    /// `pass` reads remain and holding it otherwise.
    fn hold_new_read(&mut self) {
        let Some(hold @ ReadHold { held: None, .. }) = &mut self.read_hold else {
            return;
        };
        let Some(token) = last_read(&self.control).filter(|token| Some(*token) != hold.seen) else {
            return;
        };
        hold.seen = Some(token);
        if hold.pass > 0 {
            hold.pass -= 1;
        } else {
            self.control.hold(token);
            hold.held = Some(token);
        }
    }

    /// Starts keeping a copy of each chain the device accepts, which the bridge
    /// carries to the client where the chain is the client's.
    pub(super) fn tap(&mut self) {
        self.tapped = Some(Vec::new());
    }

    /// The datagrams carried since the tap, ending it.
    pub(super) fn tapped(&mut self) -> Vec<Vec<u8>> {
        let datagram = |chain: Vec<u8>| chain[FRAME_OVERHEAD..].to_vec();
        self.tapped_chains().into_iter().map(datagram).collect()
    }

    /// The chains carried since the tap, each with its wire headers ahead of
    /// its datagram, ending the tap.
    pub(super) fn tapped_chains(&mut self) -> Vec<Vec<u8>> {
        self.tapped.take().unwrap_or_default()
    }

    /// Whether a datagram carried since the tap satisfies `found`.
    pub(super) fn carried_any(&self, found: impl Fn(&[u8]) -> bool) -> bool {
        let found = |chain: &Vec<u8>| found(&chain[FRAME_OVERHEAD..]);
        self.tapped
            .as_ref()
            .is_some_and(|tapped| tapped.iter().any(found))
    }

    /// The read the armed hold caught.
    pub(super) fn held_read(&self) -> Option<crate::storage::CommandToken> {
        self.read_hold.as_ref().and_then(|hold| hold.held)
    }

    /// The device keeps every chain it accepts until a stop returns it.
    pub(super) fn withhold_returns(&mut self) {
        self.port().cleanup = (0, 0);
    }

    /// The device returns every chain it holds within a turn.
    pub(super) fn return_within_turn(&mut self) {
        self.port().cleanup = (0, usize::MAX);
    }

    /// Header buffers the device holds.
    pub(super) fn chains_held(&self) -> u32 {
        self.out(PoolKind::PacketHeader)
    }

    /// Buffers of the arena's `kind` pool out of it.
    pub(super) fn out(&self, kind: PoolKind) -> u32 {
        let report = self.arena.report(kind);
        report.count - report.free
    }

    /// The client's source slots still holding a piece.
    fn sources_held(&self) -> usize {
        self.client
            .sources()
            .iter()
            .filter(|slot| slot.piece().is_some())
            .count()
    }

    pub(super) fn census(&self) -> RequestCensus {
        self.owner.census()
    }

    pub(super) fn ledger(&self, storage: &Storage<TestPlatform>) -> RawPartition {
        storage.pool_report().unwrap().ledger.unwrap().raw
    }
}

impl Composed<'_> {
    /// Starts an upload of `object` under `name` and drives it through PREPARE; returns the request.
    fn prepare(&mut self, name: u8, object: &[u8]) -> super::requests::RequestId {
        let id = self
            .client
            .put(
                key(name),
                crate::storage::CacheVersion(0),
                self.turn * 100,
                2_000_000,
            )
            .unwrap();
        let mut prepared = Err(super::upload::PrepareRefused::Phase);
        for _ in 0..400 {
            self.turn();
            prepared = self.client.prepare(id, 0, object.len() as u32, 60_000);
            if prepared != Err(super::upload::PrepareRefused::Phase) {
                break;
            }
        }
        assert_eq!(prepared, Ok(()));
        id
    }

    /// Supplies every fragment of `object` to the upload `id` as READY admits them.
    fn supply(&mut self, id: super::requests::RequestId, object: &[u8]) {
        let count = object.len().div_ceil(8192);
        let mut next = 0;
        for _ in 0..400 {
            while next < count {
                let piece = &object[next * 8192..object.len().min((next + 1) * 8192)];
                if self.client.supply(id, next as u32, piece).is_err() {
                    break;
                }
                next += 1;
            }
            if next == count {
                break;
            }
            self.turn();
        }
        assert_eq!(next, count, "every fragment supplied");
    }

    fn outcome(&self, id: super::requests::RequestId) -> Option<UploadOutcome> {
        self.client.put_outcome(id)
    }

    fn storage_writes(&self) -> Vec<crate::storage::CommandToken> {
        write_tokens(&self.control)
    }
}

/// The GET schedule over the composed endpoint: a 40,000-byte object reads
/// back exact through chains the mock accepts and keeps. Each held chain pins
/// its chunk's read-response source, so the read stalls once the device holds
/// its two chunks and resumes only as the device returns them; the owner's
/// request drains until every chain is back, and the extent ledger is
/// unchanged.
#[test]
fn a_get_through_the_mock_port_reads_back_exact_and_drains_after_the_device_returns() {
    let storage = storage(8);
    let object = payload(40_000, 11);
    let mut c = composed(&storage, &[(key(1), 0, &object)], |_| {});
    let before = c.ledger(&storage);
    c.withhold_returns();
    let id = c
        .client
        .get(key(1), 0, 1 << 20, c.turn * 100, 30_000_000)
        .unwrap();
    let mut bytes = Vec::new();
    let mut stalled = 0;
    for _ in 0..200 {
        c.turn();
        let had = bytes.len();
        while let Some(fragment) = c.client.take(id) {
            bytes.extend_from_slice(fragment.bytes());
        }
        stalled = if bytes.len() == had { stalled + 1 } else { 0 };
        if stalled > 20 {
            break;
        }
    }
    assert!(
        stalled > 20,
        "the read stalls while the device holds its chains"
    );
    assert!(!bytes.is_empty() && bytes.len() < object.len());
    assert!(c.chains_held() > 0);
    assert_eq!(
        c.owner.transport().report().exhausted,
        0,
        "the header pool has room"
    );
    let sources = c.arena.report(PoolKind::ReadResponse);
    assert!(
        sources.application == 2 && sources.free > 0,
        "the device holds the read's two chunk sources while the pool has room: {sources:?}"
    );
    assert_eq!(c.client.outcome(id), None);
    assert_eq!(
        c.census().live(),
        1,
        "the request lives while the device holds its chains"
    );
    // The device returns one chain per turn.
    c.port().cleanup = (0, 1);
    for _ in 0..400 {
        c.turn();
        while let Some(fragment) = c.client.take(id) {
            bytes.extend_from_slice(fragment.bytes());
        }
        if c.client.outcome(id).is_some() {
            break;
        }
    }
    assert_eq!(c.client.outcome(id), Some(super::fetch::Outcome::Complete));
    assert_eq!(bytes, object);
    assert!(c.client.retire(id));
    c.turns(16);
    assert_eq!(c.chains_held(), 0);
    assert_eq!(c.arena.report(PoolKind::ReadResponse).nic_held, 0);
    assert_eq!(c.census().live(), 0);
    assert_eq!(c.ledger(&storage), before, "a read changes no extent");
    assert_eq!(c.owner.transport().link(), Link::Up);
    assert_eq!(
        c.carried,
        c.owner.transport().report().sent,
        "the bridge carried every chain the device accepted"
    );
}

/// The first object spans `FIRST` fragments; the second spans `FIRST + 1`.
const FIRST: u32 = 64;

/// The DATA frames among `chains`, the chains of a capture with no fault in
/// which one GET transfers, each as the device accepted it: its request's
/// wire ID and its fragment index, from the frame's own header, and the
/// offset of its UDP source port from the owner's base port, from the wire
/// headers of the same chain. Every chain holds a frame the codec reads, and
/// a frame of another kind is passed over.
fn data_frames(chains: &[Vec<u8>]) -> Vec<(u64, u32, u16)> {
    let data = |chain: &Vec<u8>| {
        let frame = parse(Crc32c::detect(), &chain[FRAME_OVERHEAD..], false)
            .expect("every chain the device accepted holds a frame the codec reads");
        let header = frame.header();
        // The UDP header stands behind the Ethernet header's 14 bytes and the IPv4 header's 20, and opens with the source port.
        let port = u16::from_be_bytes([chain[34], chain[35]]);
        (header.kind == Kind::Data).then(|| (header.request, header.index, port - LOCAL.port))
    };
    chains.iter().filter_map(data).collect()
}

#[test]
fn a_complete_get_sends_each_fragment_from_the_port_its_slot_and_index_select() {
    let stripe = (FIRST * FRAGMENT_LEN) as usize;
    // On the fixture's 4 MiB device, 928 units of 4 KiB hold both objects while preserving the watermark floor.
    let shape = Shape {
        units: 928,
        slots: 4,
    };
    let storage = sequence_storage_with_body(stripe + 1, shape);
    let (short, long) = (payload(stripe, 41), payload(stripe + 1, 42));
    let objects = [(key(1), 0, &short[..]), (key(2), 0, &long[..])];
    let mut c = composed(&storage, &objects, |_| {});
    // Tuple fields: object ID, expected object bytes, final fragment index, wire slot.
    let gets = [(1, &short, FIRST - 1, 0), (2, &long, FIRST, 1)];
    let mut complete = Vec::new();
    for (name, object, last, slot) in gets {
        c.tap();
        let id = c
            .client
            .get(key(name), 0, 1 << 20, c.turn * 100, 30_000_000)
            .unwrap();
        // The frames carry the GET's wire ID, which the client keeps apart from its table handle.
        let wire = c
            .client
            .get_wire(id)
            .expect("an admitted GET has a wire ID");
        assert_eq!(RequestId::from_wire(wire).slot(), slot, "object {name}");
        let mut bytes = Vec::new();
        for _ in 0..20_000 {
            c.turn();
            collect(&mut c.client, id, &mut bytes);
            if c.client.outcome(id).is_some() {
                break;
            }
        }
        assert_eq!(c.client.outcome(id), Some(super::fetch::Outcome::Complete));
        assert!(
            bytes == *object,
            "the GET of object {name} returned every byte"
        );
        let frames = data_frames(&c.tapped_chains());
        let mut indices: Vec<u32> = frames.iter().map(|(_, index, _)| *index).collect();
        indices.sort_unstable();
        indices.dedup();
        assert_eq!(indices, (0..=last).collect::<Vec<_>>(), "object {name}");
        for (request, index, port) in frames {
            assert_eq!(request, wire, "fragment {index} of object {name}");
            let expected = ((u32::from(slot) + index) % u32::from(LOCAL.ports)) as u16;
            assert_eq!(port, expected, "fragment {index} of object {name}");
        }
        // The GET stays unretired, so the next one takes the wire slot behind it.
        complete.push((name, id));
    }
    for (name, id) in complete {
        assert!(c.client.retire(id), "the GET of object {name} retires");
    }
}

const OBJECT: usize = 253_888;

const _: () = assert!(400 < super::fetch::GAP_WAIT_US && super::fetch::GAP_WAIT_US < 600);

fn storage_of_31_fragments() -> Storage<TestPlatform> {
    let shape = Shape {
        units: 928,
        slots: 4,
    };
    sequence_storage_with_body(OBJECT, shape)
}

fn on_eight_ports<'s>(storage: &'s Storage<TestPlatform>, object: &[u8]) -> Composed<'s> {
    let objects = [(key(1), 0, object)];
    composed_at(
        (EIGHT, COUNT),
        storage,
        &objects,
        |_| {},
        std::slice::from_ref(&PEER),
    )
}

fn get_whole(c: &mut Composed<'_>, object: &[u8]) -> (RequestId, u64) {
    let id = c
        .client
        .get(key(1), 0, 1 << 20, c.turn * 100, 30_000_000)
        .unwrap();
    let wire = c
        .client
        .get_wire(id)
        .expect("an admitted GET has a wire ID");
    let mut bytes = Vec::new();
    for _ in 0..40_000 {
        c.turn();
        collect(&mut c.client, id, &mut bytes);
        if c.client.outcome(id).is_some() {
            break;
        }
    }
    assert_eq!(c.client.outcome(id), Some(super::fetch::Outcome::Complete));
    assert!(bytes == object, "the GET returned every byte");
    (id, wire)
}

fn left_by_index(frames: &[(u64, u32, u16)], wire: u64) -> ([u32; 8], Vec<(u32, u16)>) {
    let slot = u32::from(RequestId::from_wire(wire).slot());
    let (mut left, mut resent) = ([0u32; 8], Vec::new());
    let mut sent = [false; 64];
    for &(request, index, port) in frames {
        assert_eq!(request, wire, "fragment {index}");
        let first = (slot + index) % 8;
        if std::mem::replace(&mut sent[index as usize], true) {
            assert_ne!(
                u32::from(port),
                first,
                "a resend of fragment {index} leaves from another port than its first send"
            );
            resent.push((index, port));
        } else {
            assert_eq!(
                u32::from(port),
                first,
                "fragment {index} first leaves from the port its slot and index select"
            );
            left[usize::from(port)] += 1;
        }
    }
    (left, resent)
}

/// A port of three payload descriptors whose device returns none for twenty turns runs out of them ahead of its header buffers, with more of the body due. The owner stages the frames it has room for alone: no send finds a pool empty, and the client reads the owner's sequences with no gap.
#[test]
fn a_round_stages_no_frame_that_the_port_has_no_descriptor_for() {
    let storage = storage_of_31_fragments();
    let object = payload(OBJECT, 43);
    let objects = [(key(1), 0, &object[..])];
    let mut c = composed_at((EIGHT, 3), &storage, &objects, |_| {}, &[PEER]);
    c.withhold_returns();
    c.tap();
    let now_us = c.turn * 100;
    let id = c
        .client
        .get(key(1), 0, 1 << 20, now_us, 30_000_000)
        .unwrap();
    c.turns(20);
    c.return_within_turn();
    let mut bytes = Vec::new();
    for _ in 0..4_000 {
        c.turn();
        collect(&mut c.client, id, &mut bytes);
    }
    assert!(bytes == object, "the GET returned every byte");
    let sequence = |chain: &Vec<u8>| {
        let frame = parse(Crc32c::detect(), &chain[FRAME_OVERHEAD..], false);
        frame.expect("a frame the codec reads").header().sequence
    };
    let sequences: Vec<u64> = c.tapped_chains().iter().map(sequence).collect();
    assert!(sequences.is_sorted_by(|a, b| a + 1 == *b), "{sequences:?}");
    assert_eq!(c.owner.transport().report().exhausted, 0);
    let short = c.owner.report().short_of_room;
    assert!(
        short > 0,
        "the owner counts the rounds that the port cut short"
    );
    let line = crate::host::serve::refusal_line(&c.owner).expect("a count above zero has a line");
    assert!(
        line.contains(&format!(" followers 0 short_of_room {short} volume ")),
        "{line}"
    );
}

#[test]
fn two_consecutive_gets_of_31_fragments_each_leave_over_the_eight_source_ports() {
    let storage = storage_of_31_fragments();
    let object = payload(OBJECT, 43);
    let mut c = on_eight_ports(&storage, &object);
    for get in 0..2 {
        c.tap();
        let (id, wire) = get_whole(&mut c, &object);
        assert_eq!(
            RequestId::from_wire(wire).slot(),
            0,
            "GET {get} takes the wire slot the GET before it freed"
        );
        let frames = data_frames(&c.tapped_chains());
        assert_eq!(frames.len(), 31, "GET {get}: each fragment leaves once");
        assert_eq!(
            left_by_index(&frames, wire).0,
            [4, 4, 4, 4, 4, 4, 4, 3],
            "GET {get}: fragments per source port"
        );
        assert!(c.client.retire(id), "GET {get} retires");
        c.turns(16);
    }
}

#[test]
fn fragments_that_eight_flows_reorder_inside_the_gap_wait_draw_no_gap_ack_and_no_resend() {
    let storage = storage_of_31_fragments();
    let object = payload(OBJECT, 44);
    let mut c = on_eight_ports(&storage, &object);
    let before = (c.client.fetch_report(), c.owner.serve_report());
    c.flows = Some(Flows::delayed([0, 4, 1, 3, 2, 4, 0, 3]));
    c.tap();
    let (_, wire) = get_whole(&mut c, &object);
    let frames = data_frames(&c.tapped_chains());
    let (fetch, serve) = (c.client.fetch_report(), c.owner.serve_report());
    assert!(
        fetch.reordered > before.0.reordered,
        "fragments arrive behind higher ones of their request"
    );
    assert_eq!(
        (
            fetch.gap_acks - before.0.gap_acks,
            serve.hole_resends - before.1.hole_resends,
            serve.retries - before.1.retries,
            frames.len(),
        ),
        (0, 0, 0, 31),
        "gap ACKs, hole resends, retries and DATA frames of a GET whose longest hole lasts 400 us"
    );
    assert_eq!(left_by_index(&frames, wire).0, [4, 4, 4, 4, 4, 4, 4, 3]);
}

#[test]
fn a_flow_that_holds_its_fragments_past_the_gap_wait_draws_resends_from_the_next_port() {
    let storage = storage_of_31_fragments();
    let object = payload(OBJECT, 45);
    let mut c = on_eight_ports(&storage, &object);
    let before = (c.client.fetch_report(), c.owner.serve_report());
    c.flows = Some(Flows::delayed([0, 0, 0, 6, 0, 0, 0, 0]));
    c.tap();
    let (_, wire) = get_whole(&mut c, &object);
    let frames = data_frames(&c.tapped_chains());
    let (fetch, serve) = (c.client.fetch_report(), c.owner.serve_report());
    assert!(
        fetch.gap_acks > before.0.gap_acks,
        "a hole of six turns of 100 us outlasts the gap wait"
    );
    let resent = (serve.hole_resends - before.1.hole_resends) as usize;
    assert!(resent > 0, "the owner resends the holes a gap ACK names");
    assert_eq!(frames.len(), 31 + resent, "first sends and hole resends");
    let (left, again) = left_by_index(&frames, wire);
    assert_eq!(left, [4, 4, 4, 4, 4, 4, 4, 3]);
    assert_eq!(again.len(), resent);
    assert!(
        again
            .iter()
            .all(|&(index, port)| index % 8 == 3 && port == 4),
        "each resend is a fragment of the slow flow, from the port behind it: {again:?}"
    );
}

/// Each ACK of a GET is lost in a run of its own. The next receipt leaves at most one gap wait behind the first fragment it names, so the loss costs the GET five turns of 100 us and two of the link's, and no fragment leaves twice.
#[test]
fn a_lost_ack_costs_a_get_at_most_one_gap_wait_and_no_second_fragment() {
    use super::fetch::GAP_WAIT_US;
    use super::rules::{Chain, Effect, MANIFEST, Rule, Selector};

    let object = payload(OBJECT, 48);
    let run = |lost: Option<u32>| {
        let storage = storage_of_31_fragments();
        let mut c = on_eight_ports(&storage, &object);
        let before = c.owner.serve_report();
        let acks = Selector::All(vec![Selector::Kind(Kind::Ack), Selector::Toward(1)]);
        let rule =
            Rule::new(acks, Effect::Drop).window(lost.unwrap_or(0), u32::from(lost.is_some()));
        let chain = Chain::new(vec![rule], &[1], &MANIFEST).expect("a chain within the manifest");
        c.net.borrow_mut().set_rules(chain);
        c.tap();
        let begun = c.turn;
        get_whole(&mut c, &object);
        let turns = c.turn - begun;
        let frames = data_frames(&c.tapped_chains()).len();
        let retries = c.owner.serve_report().retries - before.retries;
        let net = c.net.borrow();
        let sent = net.rules().captures().iter();
        let sent = sent.filter(|frame| frame.toward == 1 && frame.kind == Some(Kind::Ack));
        (turns, frames, retries, sent.count() as u32)
    };
    let (clean, frames, retries, acks) = run(None);
    assert_eq!((frames, retries), (31, 0), "premise: a clean GET");
    assert!(
        acks > 8,
        "premise: an owner of small buffers needs its ACKs"
    );
    for lost in 0..acks {
        let (turns, frames, retries, _) = run(Some(lost));
        assert_eq!((frames, retries), (31, 0), "ACK {lost} of {acks} lost");
        assert!(
            turns <= clean + GAP_WAIT_US / 100 + 2,
            "ACK {lost} of {acks} lost: {turns} turns for {clean}"
        );
    }
}

fn dead_flows(dead: &'static [u16]) -> Flows {
    let mut flows = Flows::delayed([0; 8]);
    flows.lose = Box::new(move |chain| {
        let offset = u16::from_be_bytes([chain[34], chain[35]]) - LOCAL.port;
        dead.contains(&offset)
    });
    flows
}

#[test]
fn one_dead_flow_of_eight_costs_each_of_its_fragments_one_resend_and_ends_no_get() {
    let storage = storage_of_31_fragments();
    let object = payload(OBJECT, 46);
    let mut c = on_eight_ports(&storage, &object);
    let before = (c.client.fetch_report(), c.owner.serve_report());
    c.flows = Some(dead_flows(&[3]));
    c.tap();
    let (_, wire) = get_whole(&mut c, &object);
    let frames = data_frames(&c.tapped_chains());
    let (fetch, serve) = (c.client.fetch_report(), c.owner.serve_report());
    let (left, again) = left_by_index(&frames, wire);
    assert_eq!(left, [4, 4, 4, 4, 4, 4, 4, 3]);
    assert_eq!(
        again,
        [(3, 4), (11, 4), (19, 4), (27, 4)],
        "each fragment of the dead flow leaves once more, from the port behind it"
    );
    assert_eq!(
        (
            serve.hole_resends - before.1.hole_resends,
            serve.retries - before.1.retries,
            fetch.get_retries - before.0.get_retries,
            fetch.ack_retries - before.0.ack_retries,
            c.flows.as_ref().map(|flows| flows.lost),
        ),
        (4, 0, 0, 0, Some(4)),
        "hole resends, the owner's retries, the client's GET and ACK retries, and the chains the path dropped"
    );
}

#[test]
fn two_dead_flows_side_by_side_cost_each_lost_fragment_one_resend_and_end_no_get() {
    let storage = storage_of_31_fragments();
    let object = payload(OBJECT, 47);
    let mut c = on_eight_ports(&storage, &object);
    let before = c.owner.serve_report();
    c.flows = Some(dead_flows(&[3, 4]));
    c.tap();
    let (_, wire) = get_whole(&mut c, &object);
    let frames = data_frames(&c.tapped_chains());
    let serve = c.owner.serve_report();
    let (left, again) = left_by_index(&frames, wire);
    assert_eq!(left, [4, 4, 4, 4, 4, 4, 4, 3]);
    for index in [3, 11, 19, 27] {
        let ports: Vec<u16> = (again.iter().filter(|resend| resend.0 == index))
            .map(|resend| resend.1)
            .collect();
        assert_eq!(
            ports,
            [5],
            "fragment {index} leaves again once, in the hole round behind the stall's retry, two ports past its own"
        );
    }
    for index in [4, 12, 20, 28] {
        let ports: Vec<u16> = (again.iter().filter(|resend| resend.0 == index))
            .map(|resend| resend.1)
            .collect();
        assert_eq!(
            ports,
            [5],
            "fragment {index} leaves again once, by the retry of the stall, one port past its own"
        );
    }
    assert_eq!(
        (
            serve.hole_resends - before.hole_resends,
            serve.retries - before.retries
        ),
        (4, 4),
        "hole resends and the owner's retries: each stall's first retry resends the last sent fragment alone, and the ACK it draws names the other as a hole"
    );
}

#[test]
fn gets_of_31_fragments_end_complete_under_loss_and_reordering_between_flows() {
    use crate::sim::round::ROOTS;
    use crate::storage::seeded::SplitMix64;

    for root in ROOTS {
        let storage = storage_of_31_fragments();
        let object = payload(OBJECT, root);
        let mut c = on_eight_ports(&storage, &object);
        let mut draws = SplitMix64::new(root);
        let delay = std::array::from_fn(|_| draws.next_u64() % 8);
        let lost_data = Rc::new(RefCell::new(0usize));
        let counted = Rc::clone(&lost_data);
        let mut flows = Flows::delayed(delay);
        flows.lose = Box::new(move |chain| {
            let lost = draws.next_u64().is_multiple_of(8);
            let frame = parse(Crc32c::detect(), &chain[FRAME_OVERHEAD..], false);
            if lost && frame.is_ok_and(|frame| frame.header().kind == Kind::Data) {
                *counted.borrow_mut() += 1;
            }
            lost
        });
        c.flows = Some(flows);
        c.tap();
        let (id, wire) = get_whole(&mut c, &object);
        let frames = data_frames(&c.tapped_chains());
        let lost_data = *lost_data.borrow();
        let flows = c.flows.as_ref().expect("the flows stand");
        assert!(
            lost_data > 0 && flows.lost as usize >= lost_data,
            "root {root}: the path drops DATA frames: {lost_data} of {} chains",
            flows.lost
        );
        assert!(
            frames.len() >= 31 + lost_data,
            "root {root}: each lost fragment leaves again: {} frames, {lost_data} lost",
            frames.len()
        );
        let (left, again) = left_by_index(&frames, wire);
        assert_eq!(
            (left, again.len()),
            ([4, 4, 4, 4, 4, 4, 4, 3], frames.len() - 31),
            "root {root}: the first sends per port, and the resends"
        );
        assert!(c.client.retire(id), "root {root}: the GET retires");
    }
}

impl Composed<'_> {
    /// Whether the owner's storage maps `name` now, through a fresh registration.
    fn visible(&self, storage: &Storage<TestPlatform>, name: u8) -> bool {
        let mut reader = storage.register().unwrap();
        reader
            .lookup(&key(name), 4, &mut crate::storage::WorkBudget::new(1 << 16))
            .is_ok()
    }
}

/// Drives the PUT-beside-GET schedule up to the owner's recovery: two
/// source-backed fragments uploaded with their NIC returns withheld and both
/// writes held, then a GET.
/// Returns the upload, the GET, the two held write tokens and the ledger the
/// held writes keep reserved.
fn put_beside_partial_get(
    c: &mut Composed<'_>,
    storage: &Storage<TestPlatform>,
    object: &[u8],
    published: &[u8],
) -> (
    super::requests::RequestId,
    super::requests::RequestId,
    Vec<crate::storage::CommandToken>,
    RawPartition,
) {
    let before = c.storage_writes().len();
    let id = c.prepare(5, object);
    c.net
        .borrow_mut()
        .set_tx_release(super::link::TxRelease::Withheld);
    c.supply(id, object);
    c.holding = Some((before, Vec::new()));
    for _ in 0..40 {
        c.hold_new_writes();
        if c.holding.as_ref().is_some_and(|(_, held)| held.len() == 2) {
            break;
        }
        c.turn();
    }
    let (_, held_writes) = c.holding.take().expect("holding");
    assert_eq!(
        held_writes.len(),
        2,
        "the payload and header writes are held"
    );
    assert_eq!(
        c.net.borrow().withheld(),
        2,
        "the NIC holds both DATA sources"
    );
    assert_eq!(c.sources_held(), 2);
    assert_eq!(c.outcome(id), None);
    let reserved = c.ledger(storage);
    assert_eq!(
        reserved.reserved,
        object.len(),
        "the fill holds the upload's bytes reserved"
    );
    c.port().cleanup = (0, 0);
    let held_before = c.port().held.len();
    let sent_before = c.owner.transport().report().sent;
    let get = c
        .client
        .get(key(1), 0, 1 << 20, c.turn * 100, 2_000_000)
        .unwrap();
    let mut bytes = Vec::new();
    let mut custody = None;
    let mut armed = false;
    for _ in 0..60 {
        c.turn();
        if !armed && c.owner.transport().report().sent > sent_before {
            let port = c.port();
            port.accept = 1;
            port.uncertain = true;
            armed = true;
        }
        while let Some(fragment) = c.client.take(get) {
            bytes.extend_from_slice(fragment.bytes());
        }
        if custody.is_none() && c.owner.transport().report().quarantined == 1 {
            custody = Some((c.chains_held(), c.port().held.len()));
        }
    }
    assert_eq!(
        custody,
        Some((held_before as u32 + 3, held_before + 3)),
        "before recovery the device holds DATA 0 and DATA 1 accepted and DATA 2 quarantined, and the pools hold exactly the device's chains"
    );
    assert_eq!(
        c.owner.transport().report().quarantined,
        1,
        "one chain was kept uncertain"
    );
    assert_eq!(
        bytes.len(),
        2 * FRAGMENT_LEN as usize,
        "the GET got exactly the two accepted DATA fragments, never the uncertain one"
    );
    assert!(
        bytes == published[..bytes.len()],
        "the accepted DATA bytes are exact"
    );
    assert_eq!(
        c.outcome(id),
        None,
        "the upload stays undecided while its writes are held"
    );
    assert!(!c.visible(storage, 5));
    assert_eq!(
        c.ledger(storage),
        reserved,
        "the held writes keep the extent reserved"
    );
    (id, get, held_writes, reserved)
}

/// The PUT schedule beside a GET whose recovery proves the stop and fails the
/// restart: the link goes down with every held chain returned, the upload
/// publishes only once the held writes end, the client learns Unknown and
/// never a false Published, its device-held sources stay held until the NIC
/// returns them, and the owner closes once its custody drained.
#[test]
fn a_put_beside_a_partially_transmitted_get_publishes_only_after_its_held_write() {
    let storage = storage(8);
    let object = payload(2 * 8192, 21);
    let published = payload(40_000, 22);
    let mut c = composed(&storage, &[(key(1), 0, &published)], |port| {
        port.restart_error = Some(libc::EIO);
    });
    let (id, get, held_writes, _) = put_beside_partial_get(&mut c, &storage, &object, &published);
    assert_eq!(
        c.owner.transport().link(),
        Link::Down,
        "the restart failed after a proven stop"
    );
    assert_eq!(c.chains_held(), 0, "the proven stop returned every chain");
    for token in &held_writes {
        c.control.release(*token);
    }
    c.turns(40);
    assert!(
        c.visible(&storage, 5),
        "the fill published once its writes ended"
    );
    assert_eq!(c.ledger(&storage).reserved, 0);
    assert_eq!(c.outcome(id), None, "no RESULT crosses the down link");
    assert_eq!(c.sources_held(), 2, "the client's sources stay device-held");
    // The client's resends run out against the down link: the upload ends
    // Unknown, which keeps the device-held sources until the NIC returns them,
    // and the GET ends short of Complete.
    c.turns_until(400_000, |c| c.outcome(id).is_some());
    assert_eq!(c.outcome(id), Some(UploadOutcome::Unknown));
    c.turns_until(400_000, |c| c.client.outcome(get).is_some());
    assert!(
        matches!(
            c.client.outcome(get),
            Some(super::fetch::Outcome::Incomplete(_) | super::fetch::Outcome::Failed(_))
        ),
        "the GET ends short of Complete after its accepted prefix: {:?}",
        c.client.outcome(get)
    );
    assert_eq!(c.sources_held(), 2);
    c.net.borrow_mut().release_tx();
    c.turns(4);
    assert_eq!(c.sources_held(), 0, "the NIC's return frees the sources");
    let _ = c.owner.close(c.turn * 100);
    c.turns(40);
    assert_eq!(
        c.owner.blockers(),
        None,
        "the owner drained: every chain returned, every request ended"
    );
}

/// The same schedule under an unproven stop: the link is lost with every chain
/// the device holds kept, the ledgers stay where the held writes left them
/// through the upload's deadline, the extent returns unpublished once the
/// writes end, and the GET whose chains the lost device holds alone keeps the
/// owner's close blocked.
#[test]
fn an_unproven_stop_beside_a_held_upload_retains_custody_and_blocks_the_close() {
    let storage = storage(8);
    let object = payload(2 * 8192, 23);
    let published = payload(40_000, 24);
    let mut c = composed(&storage, &[(key(1), 0, &published)], |port| {
        port.proven_stops = 0
    });
    let (id, get, held_writes, reserved) =
        put_beside_partial_get(&mut c, &storage, &object, &published);
    assert_eq!(
        c.owner.transport().link(),
        Link::Lost,
        "the stop was unproven"
    );
    let held = c.chains_held();
    assert!(held > 0, "the device keeps every chain it held");
    c.turns(40);
    assert_eq!(c.chains_held(), held, "no chain returned");
    assert_eq!(
        c.ledger(&storage),
        reserved,
        "the held writes keep the extent reserved"
    );
    assert_eq!(c.outcome(id), None);
    assert!(!c.visible(&storage, 5));
    // The owner's upload deadline passes with the writes still held: the fill
    // keeps its extent reserved until its writes end, then frees it unpublished.
    c.turns(25_000);
    assert_eq!(
        c.ledger(&storage),
        reserved,
        "a timed-out fill keeps its held writes' extent"
    );
    assert_eq!(
        (c.census().active, c.census().draining),
        (0, 2),
        "the timed-out upload drains until its writes end, the GET until its chains return"
    );
    assert!(!c.visible(&storage, 5));
    for token in &held_writes {
        c.control.release(*token);
    }
    c.turns(40);
    assert_eq!(
        c.ledger(&storage).reserved,
        0,
        "the writes ended and the extent returned"
    );
    assert!(
        !c.visible(&storage, 5),
        "a timed-out upload publishes nothing"
    );
    let _ = c.owner.close(c.turn * 100);
    c.turns(40);
    assert_eq!(c.chains_held(), held, "a lost device returns nothing");
    let blockers = c.owner.blockers().expect("the close stays blocked");
    assert_eq!(
        (blockers.census.active, blockers.census.draining),
        (0, 1),
        "the GET holding the device's chains: {blockers:?}"
    );
    assert!(
        !matches!(c.client.outcome(get), Some(super::fetch::Outcome::Complete)),
        "the GET's client never learns Complete across the lost link"
    );
}

#[test]
fn a_serving_owner_stops_serving_on_sigterm_and_closes_once_its_work_in_flight_drains() {
    let scenario = || {
        let storage = storage(8);
        let object = payload(40_000, 5);
        let mut c = composed(&storage, &[(key(1), 0, &object)], |_| {});
        c.withhold_returns();
        let id = c
            .client
            .get(key(1), 0, 1 << 20, c.turn * 100, 30_000_000)
            .unwrap();
        // A non-default inherited action, with its own flags and mask, stands in for a harness's handler.
        extern "C" fn inherited_handler(
            _: libc::c_int,
            _: *mut libc::siginfo_t,
            _: *mut libc::c_void,
        ) {
        }
        /// Puts the test process's own SIGTERM action back when dropped, on a failed assertion as on success.
        struct Restore(libc::sigaction);
        impl Drop for Restore {
            fn drop(&mut self) {
                // SAFETY: restores an action `sigaction` reported for this process.
                unsafe { libc::sigaction(libc::SIGTERM, &self.0, std::ptr::null_mut()) };
            }
        }
        // SAFETY: installs a handler that does nothing, saving the test process's own action to restore below.
        let original = Restore(unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = inherited_handler
                as extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void)
                as libc::sighandler_t;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaddset(&mut action.sa_mask, libc::SIGUSR1);
            let mut original: libc::sigaction = std::mem::zeroed();
            assert_eq!(libc::sigaction(libc::SIGTERM, &action, &mut original), 0);
            original
        });
        let inherited = sigterm_action();
        let mut serving = super::serving::Serving::start(std::time::Duration::from_secs(600));
        let mut served = 0;
        while serving.keep() {
            c.turn();
            served += 1;
            while c.client.take(id).is_some() {}
            if served == 8 {
                assert!(c.chains_held() > 0, "the device holds the GET's chains");
                // SAFETY: raises SIGTERM on this thread, whose handler `Serving::start` installed.
                assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
            }
            assert!(served < 100, "the close request stops the loop");
        }
        assert_eq!(
            served, 8,
            "the loop stops at the first check after the signal"
        );
        assert!(!serving.keep(), "the close request holds");
        assert!(serving.signalled());
        drop(serving);
        // A loop its time limit ended stays unsignalled, whatever arrives after the last `keep`.
        let mut timed = super::serving::Serving::start(std::time::Duration::from_millis(1));
        while timed.keep() {}
        // SAFETY: raises SIGTERM on this thread, whose handler `Serving::start` installed.
        assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        assert!(
            !timed.signalled(),
            "a signal after the time limit ended the loop does not make the run a signalled one"
        );
        drop(timed);
        let restored = sigterm_action();
        drop(original);
        assert_eq!(
            restored.sa_sigaction, inherited.sa_sigaction,
            "dropping the loop restores the SIGTERM handler the test inherited"
        );
        assert_eq!(
            restored.sa_flags, inherited.sa_flags,
            "dropping the loop restores the inherited action's flags, SA_SIGINFO included"
        );
        // SAFETY: reads membership in a mask `sigaction` filled.
        assert_eq!(
            unsafe { libc::sigismember(&restored.sa_mask, libc::SIGUSR1) },
            1,
            "dropping the loop restores the inherited action's mask"
        );
        let _ = c.owner.close(c.turn * 100);
        c.turns(4);
        assert!(
            c.owner.blockers().is_some(),
            "the close waits while the device holds the GET's chains"
        );
        c.port().cleanup = (0, 1);
        for _ in 0..400 {
            c.turn();
            while c.client.take(id).is_some() {}
            if c.owner.blockers().is_none() {
                break;
            }
        }
        assert_eq!(c.chains_held(), 0);
        assert_eq!(
            c.owner.blockers(),
            None,
            "the owner closes once every chain returned and every request ended"
        );
    };
    // The generated corpus already owns a child; run here to preserve its
    // thread-local schedule. A standalone invocation gets its own child.
    if crate::exact_child::is_child(
        "net::composed_tests::generated_orders_keep_every_listed_outcome",
    ) {
        scenario();
    } else {
        crate::exact_child::run(
            "net::composed_tests::a_serving_owner_stops_serving_on_sigterm_and_closes_once_its_work_in_flight_drains",
            std::time::Duration::from_secs(30),
            scenario,
        );
    }
}

#[test]
fn generated_orders_keep_every_listed_outcome() {
    // Keep the schedule and its SIGTERM scenario in the same child so the
    // thread-local generated order reaches every scenario without leaking
    // signal state into other tests.
    crate::exact_child::run(
        "net::composed_tests::generated_orders_keep_every_listed_outcome",
        std::time::Duration::from_secs(30),
        || {
            use crate::sim::round::{ROOTS, generated};

            for root in ROOTS {
                generated(
                    root,
                    "a_get_through_the_mock_port_reads_back_exact_and_drains_after_the_device_returns",
                    a_get_through_the_mock_port_reads_back_exact_and_drains_after_the_device_returns,
                );
                generated(
                    root,
                    "a_put_beside_a_partially_transmitted_get_publishes_only_after_its_held_write",
                    a_put_beside_a_partially_transmitted_get_publishes_only_after_its_held_write,
                );
                generated(
                    root,
                    "a_serving_owner_stops_serving_on_sigterm_and_closes_once_its_work_in_flight_drains",
                    a_serving_owner_stops_serving_on_sigterm_and_closes_once_its_work_in_flight_drains,
                );
                generated(
                    root,
                    "an_unproven_stop_beside_a_held_upload_retains_custody_and_blocks_the_close",
                    an_unproven_stop_beside_a_held_upload_retains_custody_and_blocks_the_close,
                );
                generated(
                    root,
                    "a_complete_get_sends_each_fragment_from_the_port_its_slot_and_index_select",
                    a_complete_get_sends_each_fragment_from_the_port_its_slot_and_index_select,
                );
                generated(
                    root,
                    "two_consecutive_gets_of_31_fragments_each_leave_over_the_eight_source_ports",
                    two_consecutive_gets_of_31_fragments_each_leave_over_the_eight_source_ports,
                );
                generated(
                    root,
                    "fragments_that_eight_flows_reorder_inside_the_gap_wait_draw_no_gap_ack_and_no_resend",
                    fragments_that_eight_flows_reorder_inside_the_gap_wait_draw_no_gap_ack_and_no_resend,
                );
                generated(
                    root,
                    "a_flow_that_holds_its_fragments_past_the_gap_wait_draws_resends_from_the_next_port",
                    a_flow_that_holds_its_fragments_past_the_gap_wait_draws_resends_from_the_next_port,
                );
                generated(
                    root,
                    "one_dead_flow_of_eight_costs_each_of_its_fragments_one_resend_and_ends_no_get",
                    one_dead_flow_of_eight_costs_each_of_its_fragments_one_resend_and_ends_no_get,
                );
                generated(
                    root,
                    "two_dead_flows_side_by_side_cost_each_lost_fragment_one_resend_and_end_no_get",
                    two_dead_flows_side_by_side_cost_each_lost_fragment_one_resend_and_end_no_get,
                );
                generated(
                    root,
                    "gets_of_31_fragments_end_complete_under_loss_and_reordering_between_flows",
                    gets_of_31_fragments_end_complete_under_loss_and_reordering_between_flows,
                );
            }
        },
    );
}

/// The action `sigaction` reports for SIGTERM: handler, flags and mask.
fn sigterm_action() -> libc::sigaction {
    // SAFETY: a zeroed `sigaction` is a valid out-parameter, and a null new action reads the
    // disposition without changing it.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        assert_eq!(
            libc::sigaction(libc::SIGTERM, std::ptr::null(), &mut action),
            0
        );
        action
    }
}
