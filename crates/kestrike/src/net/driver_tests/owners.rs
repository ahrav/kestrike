//! The request driver for several owners: one driver over a [`Mux`] of one link for each endpoint, beside one simulated owner for each endpoint that stands.
//!
//! Every case turns one [`Driver`] in rounds of 100 microseconds of simulated time, as the scenes of the parent module do. An owner is launched at an endpoint under a session of a shard and a tenure the case names, so two owners announce two shards and a standby announces its slot's shard at a higher tenure. Each link's datagrams toward its owner are decoded behind every turn of the driver, apart from the driver's own state: the cases judge where a request's frames went by the keys and the request fields those frames carried.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

mod rekeys;

use crate::failover::evidence::Pair;
use crate::failover::identity::Exhid;
use crate::failover::route::HighWater;
use crate::net::client::route::ShardRoutes;
use crate::net::client::{ClientConfig, ClientError, PollReport, SessionState};
use crate::net::datagram::{Datagrams, HEADER_LEN, Outgoing, Payload, PeerId, Received};
use crate::net::driver::hub::{Hub, Port};
use crate::net::driver::{
    DriverConfig, DriverError, DriverMemory, KEY_NUMBER_BASE, PeerMemory, PeerRow, SessionPolicy,
    Slot, Standing, folded, key_number, routes_needed, slots_stand,
};
use crate::net::fetch::{FetchConfig, Releases};
use crate::net::frame::{Header, Kind, OtherVersion, Status, VERSION};
use crate::net::link::{Counts, Faults, LinkEnd, Net, network};
use crate::net::memory::sources;
use crate::net::owner_tenure_tests::{
    install_deposed_view_of, install_flipped_view_of, install_retired_view_of,
    install_returned_view_of, install_view_of,
};
use crate::net::owner_tests::{
    Answered, Call, FOUR_SLOTS, Mux, PRINCIPALS, SEND_BUDGET, TestOwner, client_config, entries,
    key, payload,
};
use crate::net::ownership::{
    ActivatedEpoch, OwnershipBody, Shard, ShardGeneration, Tenure, VolumeState,
};
use crate::net::packet::{PacketPool, test_arena};
use crate::net::put_tests::{Controls, Scoped, dropped_unrun};
use crate::net::rules::Message;
use crate::sim::round::{Act, Actor, afresh, round};
use crate::storage::device::sim::media;
use crate::storage::owner_fixture::{SimControl, TestPlatform, arena};
use crate::storage::store::Client as StoreClient;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::volume_fixture::{MEDIA, prefix_layout};
use crate::storage::{CacheVersion, EngineBudget, ServingAuthority, Storage};

use super::sessions::{UNPARSEABLE, crowded};
use super::{
    Driver, ENTRIES, LIMITS, OPEN_US, OperationId, Outcome, POLICY, Plant, ROUND_US, Request,
    SHAPE, STAND, Stand, Submit, Taken, Terminal, config, fixed, home, plant, refusal_and_table,
    refusal_over, rows_kept, sealed_holder, sealed_holder_of, sealed_invalidated,
};

/// What a case launches an owner under: its shard number, its shard generation and its count of attempts, which order two tenures of one shard.
type Tenured = (u32, u64, u32);

/// The shard of slot 0 in every scene, and the shard of slot 1.
const SHARDS: [u32; 2] = [7, 9];

fn shard(number: u32) -> Shard {
    Shard::new(number).expect("a nonzero shard number")
}

/// The low byte of `endpoint`, the shard number, and the generation determine the reservation host ID. Relaunching the attachment preserves its ID even if the attempt count changes.
fn attachment(endpoint: usize, (number, generation, _): Tenured) -> Pair {
    let mut id = [0xE0; 16];
    id[1] = endpoint as u8;
    id[4..8].copy_from_slice(&number.to_le_bytes());
    id[8..].copy_from_slice(&generation.to_le_bytes());
    Pair {
        exhid: Exhid::new(id).expect("a nonzero host ID"),
        key: crate::storage::gate_fixture::own().key,
    }
}

/// One endpoint of a scene: the link to its address, the owner that stands there, and what the link carried toward it.
struct Cell<'m> {
    /// The owner; `None` while no process stands at the address, and what the driver sends there vanishes.
    owner: Option<TestOwner<'m, 'm, 'm>>,
    control: Option<SimControl>,
    coverage: Option<StoreClient<Shared, MemLog>>,
    net: Rc<RefCell<Net<'m>>>,
    /// The owner's address, which every owner launched at the endpoint joins.
    address: LinkEnd<'m>,
    receive: &'m PacketPool<'m>,
    /// The owner takes no turn.
    silent: bool,
    /// Each key a GET, a PUT BEGIN or an INVALIDATE toward the owner carried.
    keys: BTreeSet<[u8; 32]>,
    /// Each GET toward the owner, by its key and its request field.
    gets: BTreeSet<([u8; 32], u64)>,
    /// Each PUT BEGIN toward the owner, by its key and its request field.
    begins: BTreeSet<([u8; 32], u64)>,
    /// Each INVALIDATE toward the owner, by its key and its request field.
    invalidates: BTreeSet<([u8; 32], u64)>,
    /// Each HELLO toward the owner, by its bootstrap sequence, which no two bootstrap frames of a client share.
    hellos: BTreeSet<u64>,
    /// The key epoch each frame toward the owner named, and the client nonce each HELLO bore, since a case last cleared them.
    key_epochs: BTreeSet<u32>,
    hello_nonces: BTreeSet<[u8; 16]>,
}

/// The scene's transport: the multiplexer, which reports the receive ring a case sets in the place of the sum of its links' rings, for a case of a driver whose bound reads the ring at a call. Every other call is the multiplexer's, and a case reaches its members through the wrapper.
struct Ringed<'m> {
    mux: Mux<'m>,
    /// While `Some`, the receive ring the transport reports.
    ring: Option<u32>,
}

impl<'m> std::ops::Deref for Ringed<'m> {
    type Target = Mux<'m>;

    fn deref(&self) -> &Mux<'m> {
        &self.mux
    }
}

impl<'m> std::ops::DerefMut for Ringed<'m> {
    fn deref_mut(&mut self) -> &mut Mux<'m> {
        &mut self.mux
    }
}

impl<'m> crate::net::datagram::Datagrams<'m> for Ringed<'m> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'m>,
        into: &mut [Option<crate::net::packet::PacketLease<'p>>],
        meta: &mut [crate::net::datagram::Received],
    ) -> Result<usize, crate::net::datagram::DatagramError> {
        self.mux.receive(pool, into, meta)
    }

    fn rx_ring(&self) -> u32 {
        self.ring.unwrap_or_else(|| self.mux.rx_ring())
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

    fn recovery_due(&self) -> bool {
        self.mux.recovery_due()
    }

    fn egress_exceeded(&mut self) -> std::task::Poll<Option<u64>> {
        self.mux.egress_exceeded()
    }

    fn send(
        &mut self,
        batch: &[crate::net::datagram::Outgoing<'_, 'm>],
    ) -> Result<usize, crate::net::datagram::DatagramError> {
        self.mux.send(batch)
    }

    fn send_counted(
        &mut self,
        batch: &[crate::net::datagram::Outgoing<'_, 'm>],
        resends: &[u8],
    ) -> Result<usize, crate::net::datagram::DatagramError> {
        self.mux.send_counted(batch, resends)
    }
}

/// One driver beside its endpoints.
struct Owners<'m> {
    driver: Driver<'m, Ringed<'m>>,
    cells: Vec<Cell<'m>>,
    /// What each later owner starts over, the last first: a storage of its own and the arena of its volume, as the builder's controls scope it.
    homes: Vec<(&'m Storage<TestPlatform>, Scoped<'m>)>,
    routes: Arc<ShardRoutes>,
    /// The stranger's link, whose datagrams the transport attributes to no peer.
    stranger: Rc<RefCell<Net<'m>>>,
    /// Owners launched so far, which gives each its boot nonce.
    launched: u8,
    /// The next round's number; the round runs at `turn * ROUND_US`.
    turn: u64,
    /// The driver's rows behind its last turn, which [`rows_kept`] holds the next turn's rows against, and THE ROWS' WORD as that turn left it.
    rows: Vec<PeerRow>,
    changed: bool,
}

/// A scene of `endpoints` endpoints under `slots`, over links of seed `seed`, with `homes` storages for the owners its case launches and the fixtures' table of [`ENTRIES`] operations, as [`owners_of`] builds it.
fn owners(
    seed: u64,
    slots: &[Slot<'_>],
    endpoints: usize,
    homes: usize,
    body: impl FnOnce(Owners<'_>),
) {
    owners_of(ENTRIES, seed, slots, endpoints, homes, body);
}

/// A scene of `endpoints` endpoints under `slots`, over links of seed `seed`, with `homes` storages for the owners its case launches and a table of `table` operations; no owner stands until the case launches one. The driver routes by [`key_number`], each of its clients is the fixtures' client under a boot nonce of its own, and its shard route table holds the routes its build asks for. Every owner's device is made through the builder's controls, so a device control that a body keeps past the builder holds no pending command.
fn owners_of(
    table: u32,
    seed: u64,
    slots: &[Slot<'_>],
    endpoints: usize,
    homes: usize,
    body: impl FnOnce(Owners<'_>),
) {
    owners_with(POLICY, &[], table, seed, slots, (endpoints, homes), body);
}

/// The scene of [`owners_of`], with the fetch and the upload retry interval of each endpoint's client that `retries` names, in endpoint order; an endpoint it names none for keeps the fixtures' intervals.
fn owners_with(
    policy: SessionPolicy,
    retries: &[(u64, u64)],
    table: u32,
    seed: u64,
    slots: &[Slot<'_>],
    (endpoints, homes): (usize, usize),
    body: impl FnOnce(Owners<'_>),
) {
    let _sessions = crate::storage::restart_sessions();
    let homes: Vec<_> = (0..homes)
        .map(|at| home(seed + at as u64, LIMITS.body_cap as usize))
        .collect();
    // Declared behind every arena a device of the scene stands over, so each device's pending commands are dropped ahead of its arena.
    let controls = Controls::default();
    let pools: Vec<_> = (0..endpoints)
        .map(|_| crate::net::owner_tests::pool())
        .collect();
    let count = endpoints as u32;
    let (packets, sourcing) = (
        test_arena(SHAPE.batch + 24 * count, 16384),
        arena(4 * count),
    );
    let mut budget = EngineBudget::new(1 << 26);
    let kind = crate::storage::PoolKind::PacketReceive;
    let receive = PacketPool::new(&packets, kind, SHAPE.receive_reserve).unwrap();
    let boards: Vec<_> = (0..endpoints)
        .map(|_| Releases::new(SHAPE.request_slots, &mut budget).unwrap())
        .collect();
    let capacity = std::num::NonZeroU32::new(routes_needed(slots.len(), endpoints) as u32).unwrap();
    let routes = Arc::new(ShardRoutes::new(capacity, &mut budget).unwrap());
    let mut ends = Vec::new();
    let mut cells = Vec::new();
    for (at, receive) in pools.iter().enumerate() {
        let link = seed.rotate_left(at as u32 + 1);
        let (end, owner_end, net) = network(64, 8400, link, Default::default());
        ends.push(end);
        cells.push(Cell {
            owner: None,
            control: None,
            coverage: None,
            net,
            address: owner_end,
            receive,
            silent: false,
            keys: BTreeSet::new(),
            gets: BTreeSet::new(),
            begins: BTreeSet::new(),
            invalidates: BTreeSet::new(),
            hellos: BTreeSet::new(),
            key_epochs: BTreeSet::new(),
            hello_nonces: BTreeSet::new(),
        });
    }
    let (stray, _far, stranger) = network(64, 8400, seed.rotate_left(40), Default::default());
    let memory = DriverMemory {
        receive: &receive,
        endpoint: SHAPE.validate(packets.config(), 0).unwrap(),
        peers: (boards.iter())
            .map(|releases| PeerMemory {
                releases,
                sources: sources(&sourcing, 4, &mut budget).unwrap(),
            })
            .collect(),
        routes: routes.clone(),
    };
    let mut clients = vec![client_config(0); endpoints];
    for (client, &(fetch, upload)) in clients.iter_mut().zip(retries) {
        (client.fetch.retry_us, client.upload.retry_us) = (fetch, upload);
    }
    let config = DriverConfig {
        clients: &clients,
        entries: table,
        slots,
        key_function: key_number,
        policy,
        ..config()
    };
    let mut drawn = 0;
    let nonce = |nonce: &mut [u8; 16]| {
        drawn += 1;
        fixed(0xC0 + drawn)(nonce)
    };
    let transport = Ringed {
        mux: Mux::new(ends).with_stranger(stray),
        ring: None,
    };
    let keys = &entries()[..1];
    let driver = Driver::new(config, memory, transport, keys, 1, &mut budget, nonce)
        .expect("the driver builds");
    let scene = Owners {
        driver,
        cells,
        homes: (homes.iter().rev())
            .map(|(storage, buffers)| (storage, controls.scope(buffers)))
            .collect(),
        routes,
        stranger,
        launched: 0,
        turn: 0,
        rows: Vec::new(),
        changed: false,
    };
    afresh(|| body(scene));
}

/// Installs in `owner` a fenced coverage of its tenure, over a store seeded with a record of the owner's own shard, so the owner acknowledges an INVALIDATE whatever shard it was launched under. Returns the coverage's store client, which each round's cover call takes.
fn fenced_of(owner: &mut TestOwner<'_, '_, '_>) -> StoreClient<Shared, MemLog> {
    use crate::storage::page_coverage::{Fencing, Progress};
    use crate::storage::store_tests::{client, record_under};
    let session = owner.tenure();
    let record = crate::failover::records::ShardRecord {
        shard: session.shard(),
        ..record_under(session)
    };
    let store = Shared::new();
    let mut client = client(&store);
    client.create_shard(record).unwrap();
    let mut fencing = Fencing::new(&record, session, 4).unwrap();
    for at in 0..record.pages.get() {
        let fenced = (0..8).any(|_| fencing.fence(&mut client, at) == Ok(Progress::Done));
        assert!(fenced, "page {at} fences");
    }
    assert!(
        owner.install_coverage(fencing).is_ok(),
        "the coverage installs"
    );
    client
}

/// The frames of one datagram toward an owner: a packed datagram's GET frames each, and any other datagram's one frame.
fn headers(bytes: &[u8]) -> Vec<Header> {
    let first = Message::decode(0, 1, 0, bytes).header;
    let packed = first.is_some_and(|header| header.kind == Kind::Get);
    let pieces = if packed {
        HEADER_LEN
    } else {
        bytes.len().max(1)
    };
    (bytes.chunks(pieces))
        .filter_map(|piece| Message::decode(0, 1, 0, piece).header)
        .collect()
}

impl Owners<'_> {
    /// The time of the next round.
    fn now(&self) -> u64 {
        self.turn * ROUND_US
    }

    /// Starts an owner at `endpoint` under a session of `tenured`'s shard and tenure, over a spare storage and from a boot nonce of its own, with a fenced coverage of its tenure, so it acknowledges an INVALIDATE.
    fn launch(&mut self, endpoint: usize, tenured: Tenured) {
        self.launch_as(endpoint, tenured, attachment(endpoint, tenured));
    }

    /// [`launch`](Self::launch) with a token that carries `pair`.
    fn launch_as(&mut self, endpoint: usize, tenured: Tenured, pair: Pair) {
        let home = self.homes.pop().expect("a spare storage");
        let nonce = 0xA0 + self.launched;
        self.launched += 1;
        let cell = &mut self.cells[endpoint];
        let (owner, control, coverage) =
            launched(home, (tenured, pair), cell.receive, &cell.address, nonce);
        cell.coverage = Some(coverage);
        (cell.owner, cell.control) = (Some(owner), Some(control));
    }

    /// Ends the owner at `endpoint` as a process that stops: it closes, drains in rounds the driver takes its turns in, and shuts down. No owner stands at the address until a launch.
    fn kill(&mut self, endpoint: usize) {
        let now = self.now();
        self.cells[endpoint].coverage = None;
        let _ = (self.cells[endpoint].owner.as_mut())
            .expect("an owner stands")
            .close(now);
        for _ in 0..1_000 {
            let owner = self.cells[endpoint].owner.as_ref();
            if owner.is_some_and(|owner| owner.blockers().is_none()) {
                break;
            }
            self.round();
        }
        let owner = self.cells[endpoint].owner.take().expect("an owner stands");
        assert!(owner.shutdown().is_ok(), "the closed owner drained");
    }

    /// One round as one controller round: each link's advance, the driver's turn, and for each owner that stands and is not silent its device's tick and its poll with its coverage of the INVALIDATEs it holds. Behind the driver's turn each link's datagrams toward its owner are decoded, and what stands toward an address with no owner vanishes.
    fn round(&mut self) -> Option<u64> {
        let (turn, now) = (self.turn, self.now());
        let Self {
            driver,
            cells,
            stranger,
            rows,
            changed,
            ..
        } = self;
        let nets: Vec<_> = cells.iter().map(|cell| Rc::clone(&cell.net)).collect();
        let mut advance = || {
            nets.iter().for_each(|net| net.borrow_mut().advance(turn));
            stranger.borrow_mut().advance(turn);
        };
        let mut next = None;
        let seen = RefCell::new(Vec::new());
        let mut drive = || {
            next = driver.turn(now);
            *changed = rows_kept(driver, rows);
            // Every datagram toward an owner is in flight here at least once, since the owners receive after the driver's turn.
            for net in &nets {
                let mut frames = Vec::new();
                net.borrow_mut().retain(1, |bytes| {
                    frames.extend(headers(bytes));
                    true
                });
                seen.borrow_mut().push(frames);
            }
        };
        let mut acts = vec![
            Act::new(Actor::Link(0), &mut advance),
            Act::new(Actor::Client(0), &mut drive),
        ];
        round(&mut acts);
        drop(acts);
        for (cell, frames) in cells.iter_mut().zip(seen.into_inner()) {
            for header in frames {
                let asks = matches!(header.kind, Kind::Get | Kind::PutBegin | Kind::Invalidate);
                if asks {
                    cell.keys.insert(header.key);
                }
                if header.kind == Kind::Get {
                    cell.gets.insert((header.key, header.request));
                }
                if header.kind == Kind::PutBegin {
                    cell.begins.insert((header.key, header.request));
                }
                if header.kind == Kind::Invalidate {
                    cell.invalidates.insert((header.key, header.request));
                }
                if header.kind == Kind::Hello {
                    cell.hellos.insert(header.sequence);
                    cell.hello_nonces.insert(header.client_nonce);
                }
                cell.key_epochs.insert(header.key_epoch);
            }
            let Some(owner) = cell.owner.as_mut() else {
                cell.net.borrow_mut().clear(1);
                continue;
            };
            if cell.silent {
                continue;
            }
            if let Some(control) = &cell.control {
                control.tick(64);
            }
            owner.poll(now);
            if let Some(coverage) = cell.coverage.as_mut() {
                let covered = owner.cover_pending(coverage, &mut Vec::new(), now);
                assert!(covered.is_ok(), "the owner keeps its fencing");
            }
        }
        self.turn += 1;
        next
    }

    /// Rounds until `met` holds of the scene, at most `rounds`.
    fn until(&mut self, rounds: u64, what: &str, met: impl Fn(&Self) -> bool) {
        for _ in 0..rounds {
            if met(self) {
                return;
            }
            self.round();
        }
        panic!("{what} within {rounds} rounds");
    }

    /// The driver's rows, one for each endpoint.
    fn rows(&self) -> Vec<PeerRow> {
        self.driver.peers().collect()
    }

    /// Whether `endpoint` holds an active session that its slot admitted.
    fn serves(&self, endpoint: usize) -> bool {
        let row = self.rows()[endpoint];
        row.admitted && row.session.active.is_some()
    }

    /// Submits `request` for `key` at the next round's time with a deadline `wait_us` later, its buffer holding `bytes` followed by zeros up to both caps.
    fn submit(
        &mut self,
        key: [u8; 32],
        request: Request,
        bytes: &[u8],
        wait_us: u64,
    ) -> OperationId {
        let mut buffer = vec![0; (LIMITS.metadata_cap + LIMITS.body_cap) as usize];
        buffer[..bytes.len()].copy_from_slice(bytes);
        let now = self.now();
        let submit = Submit {
            key,
            request,
            intended_us: now,
            attempted_us: now,
            deadline_us: now + wait_us,
            buffer: buffer.into(),
        };
        (self.driver.submit(submit, now)).expect("the table takes the submit")
    }

    /// Rounds until operation `id` has its terminal, at most `rounds`, and takes it.
    fn end(&mut self, id: OperationId, rounds: u64) -> Terminal {
        for _ in 0..rounds {
            self.round();
            if let Taken::Done(terminal) = self.driver.take(id) {
                return terminal;
            }
        }
        panic!("the operation ends within {rounds} rounds");
    }

    /// Puts `bytes` under `key` at `version` and returns its terminal.
    fn put(&mut self, key: [u8; 32], version: u64, bytes: &[u8]) -> Terminal {
        let id = self.submit(key, put_of(version, bytes), bytes, 400_000);
        self.end(id, 4_000)
    }

    /// Queues toward the driver, on `endpoint`'s link, a HOLDER of shard `number` that the owner's key seals and no session carries, as [`sealed_holder`] makes it. The endpoint's client takes it in the next round's poll, whether or not an owner stands.
    fn holder(&mut self, endpoint: usize, number: u32) {
        let datagram = sealed_holder(number);
        self.cells[endpoint].net.borrow_mut().inject(0, &datagram);
    }
}

/// An owner started under a session of `tenured`'s shard and tenure over the spare `home`, at another end of `address`, from the boot nonce of byte `nonce`, with a fenced coverage of its tenure, so it acknowledges an INVALIDATE. Returns the owner, its device's control and the coverage's store client.
pub(super) fn launched<'s, 'm>(
    (storage, buffers): (&'s Storage<TestPlatform>, Scoped<'m>),
    ((number, generation, attempts), pair): (Tenured, Pair),
    receive: &'m PacketPool<'m>,
    address: &LinkEnd<'m>,
    nonce: u8,
) -> (
    TestOwner<'s, 'm, 'm>,
    SimControl,
    StoreClient<Shared, MemLog>,
) {
    let session = crate::storage::session_on(shard(number), generation, attempts);
    let limits = crate::storage::gate_fixture::limits();
    let authority = ServingAuthority::fixture_pair_under(limits, session, pair)
        .laid_out(prefix_layout(storage));
    let device = buffers.device_attached(storage, media(MEDIA), authority);
    let (mut owner, control) = crate::net::put_tests::start_on(
        device,
        storage,
        receive,
        vec![address.rejoin()],
        (FOUR_SLOTS, &PRINCIPALS[..1]),
        crate::entropy::fixed_draws([nonce; 16]),
    )
    .map_err(|(refused, _)| refused)
    .expect("the owner starts");
    let coverage = fenced_of(&mut owner);
    (owner, control, coverage)
}

/// A put of `bytes`, no metadata, at cache version `version`.
fn put_of(version: u64, bytes: &[u8]) -> Request {
    Request::Put {
        version: CacheVersion(version),
        metadata_len: 0,
        body_len: bytes.len() as u32,
        ttl_ms: 60_000,
    }
}

/// A two-slot list, one endpoint a slot, under the scenes' shards.
fn two_slots() -> [Slot<'static>; 2] {
    [0, 1].map(|at| Slot {
        shard: shard(SHARDS[at as usize]),
        endpoints: if at == 0 { &[0] } else { &[1] },
    })
}

/// THE LEAST OVER THE ENDPOINTS: a turn that left an INVALIDATE unsent at each of two endpoints whose clients' intervals differ returns its time plus the lesser interval. Endpoint 0's client holds 3,000 microseconds for both retry intervals and endpoint 1's a fetch retry interval of 1,000, so their intervals are 3,000 and 1,000. Both owners hold a session and then take no turn, and every send call toward either would block. One invalidate of each slot's key is submitted, in each order of the two, and the turn that offers both returns its time plus 1,000. A driver that reads endpoint 0's interval for every endpoint returns its time plus 3,000 in both orders, and one that keeps the interval armed last returns it where endpoint 0's invalidate is offered last.
#[test]
fn invalidates_unsent_at_two_endpoints_of_unlike_intervals_wait_the_lesser_interval() {
    for first in [0, 1] {
        let retries = [(3_000, 3_000), (1_000, 3_000)];
        owners_with(
            POLICY,
            &retries,
            ENTRIES,
            0x1DC,
            &two_slots(),
            (2, 2),
            |mut scene| {
                scene.launch(0, (SHARDS[0], 1, 0));
                scene.launch(1, (SHARDS[1], 1, 0));
                let both = |scene: &Owners<'_>| scene.serves(0) && scene.serves(1);
                scene.until(400, "both owners serve", both);
                for cell in &mut scene.cells {
                    cell.silent = true;
                    let blocked = crate::net::link::Faults {
                        would_block: 100,
                        ..Default::default()
                    };
                    cell.net.borrow_mut().set_faults(1, blocked);
                }
                scene.round();
                let asked = Request::Invalidate { low: 0, high: 9 };
                let ids = [first, 1 - first]
                    .map(|slot| scene.submit(key(100 + slot), asked, &[], 40_000));
                let now = scene.now();
                let next = scene.round();
                let unsent = ids.map(|id| scene.driver.admitted_us(id));
                assert_eq!(unsent, [None; 2], "premise: both INVALIDATEs wait unsent");
                assert_eq!(
                    next,
                    Some(now + 1_000),
                    "with slot {first}'s invalidate first"
                );
            },
        );
    }
}

/// What one get, one put and one invalidate of a key's object ended as, each through the driver: the put first, then the get of its bytes, then the invalidate of its version.
fn serve(scene: &mut Owners<'_>, key: [u8; 32], bytes: &[u8]) -> [Terminal; 3] {
    let put = scene.put(key, 1, bytes);
    let get = scene.submit(key, Request::Get, &[], 400_000);
    let get = scene.end(get, 4_000);
    let asked = Request::Invalidate { low: 1, high: 1 };
    let invalidate = scene.submit(key, asked, &[], 400_000);
    [put, get, scene.end(invalidate, 4_000)]
}

/// The two-slot history. Slot 1 is dark at first: its get, its put and its invalidate each end `OwnerUnavailable` by no endpoint, and no frame that carries their key reaches slot 0's owner. Then slot 1's owner starts, both owners hold a session at once, each admitted under its slot's declared shard, and a put, a get of its bytes and an invalidate of each slot's key end by that slot's endpoint, with each key's frames on its own slot's link alone. The key function is the production one: keys of first byte 100 and 102 go to slot 0, of 101 and 103 to slot 1.
fn the_two_slot_history() {
    owners(0x2510, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.until(400, "slot 0's owner serves", |scene| scene.serves(0));
        let dark = [
            (Request::Get, Vec::new()),
            (put_of(1, b"dark"), b"dark".to_vec()),
            (Request::Invalidate { low: 1, high: 1 }, Vec::new()),
        ];
        for (asked, bytes) in dark {
            let id = scene.submit(key(101), asked, &bytes, 400_000);
            let ended = scene.end(id, 4);
            assert_eq!(
                (ended.outcome, ended.endpoint),
                (Outcome::OwnerUnavailable, None),
                "a dark slot's {asked:?} ended otherwise"
            );
        }
        assert!(
            !scene.cells[0].keys.contains(&key(101)),
            "a frame of the dark slot's key reached the other slot's owner"
        );
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        let rows = scene.rows();
        for (at, row) in rows.iter().enumerate() {
            let named = row.session.active.map(|active| active.shard);
            assert_eq!(
                (row.slot, row.fault, named),
                (at as u32, None, Some(shard(SHARDS[at]))),
                "endpoint {at} holds no session of its slot's shard"
            );
        }
        // Each row reads the boot nonce of its own owner: the first launch bears 0xA0 and the second 0xA1, and neither is a client's.
        let nonce = |row: &PeerRow| row.session.active.map(|active| active.owner_nonce);
        assert_eq!(
            [nonce(&rows[0]), nonce(&rows[1])],
            [Some([0xA0; 16]), Some([0xA1; 16])],
            "the owner boot nonces the observer reads"
        );
        for (slot, first) in [(0, 100), (1, 101), (0, 102), (1, 103)] {
            let bytes = [first; 300];
            let ended = serve(&mut scene, key(first), &bytes);
            let outcomes = ended
                .each_ref()
                .map(|ended| (ended.outcome, ended.endpoint));
            let by = Some(slot);
            let expected = [Outcome::Published, Outcome::Complete, Outcome::Acknowledged];
            assert_eq!(
                outcomes,
                expected.map(|outcome| (outcome, by)),
                "key {first}"
            );
            assert_eq!(ended[1].bytes(), bytes, "key {first} read other bytes");
        }
        let of_slot = |slot: u8| BTreeSet::from([key(100 + slot), key(102 + slot)]);
        assert_eq!(
            scene.cells[0].keys,
            of_slot(0),
            "the keys slot 0's owner was asked"
        );
        assert_eq!(
            scene.cells[1].keys,
            of_slot(1),
            "the keys slot 1's owner was asked"
        );
        assert_eq!(scene.driver.counters().strangers, 0);
        // The fetch counters are summed over both clients: each endpoint completed two gets. The refusal is the driver's count of the dark slot's one get, which endpoint 1's client refused for no session.
        let counters = scene.driver.counters();
        assert_eq!(
            (
                counters.fetch.outcomes.complete,
                counters.refusals.no_session
            ),
            (4, 1),
            "the gets completed over both clients, and the one get refused"
        );
    });
}

#[test]
fn both_owners_hold_a_session_and_each_keys_requests_reach_its_slots_owner() {
    the_two_slot_history();
}

/// The control: a router that tries the next slot's endpoints behind a slot's own sends the dark slot's requests to slot 0's owner, so they end by that owner in place of `OwnerUnavailable`.
#[test]
#[should_panic(expected = "a dark slot's Get ended otherwise")]
fn negative_control_a_router_that_tries_the_next_slot_serves_a_dark_slots_request_elsewhere() {
    let _planted = plant(Plant::NextSlot);
    the_two_slot_history();
}

/// [`crowded`] on `endpoint`'s link: returns how many datagrams stood.
fn crowd(scene: &Owners<'_>, endpoint: usize, ahead: usize) -> usize {
    crowded(&scene.cells[endpoint].net, ahead, false).len()
}

/// The standing of each endpoint's policy record in a scene of two.
fn standings(scene: &Owners<'_>) -> [Standing; 2] {
    [0, 1].map(|at| scene.driver.record_of(at).standing)
}

/// Two endpoints whose silence deadlines are due in one call are read on for by the same further turns and judged each by its own record. A put of 200,000 bytes is under way at slot 0 when both owners of the two-slot scene stall, and one get of each slot's key, both admitted in one turn inside the stall, ends by its wait: both records read up under one silence deadline. Slot 0's owner takes a turn one round ahead of that deadline, and slot 1's owner is gone. At the deadline's call two datagrams that do not parse stand on endpoint 0's link ahead of its owner's, and four on endpoint 1's. The scene's transport hands each receive two datagrams of each link, and its link ends report no receive ring, so the bound is one further turn. The call's first turn draws the four dropped datagrams at the head of the two links and neither poll accepts one; the further turn draws the owner's first two datagrams and the other two dropped ones: endpoint 0's poll accepts one, which clears its deadline, and the put ends `Published` under the session it began in; endpoint 1 holds an opening that began at the deadline's time. The call drew eight datagrams. A reading that an accepted datagram of any endpoint ends unjudged leaves endpoint 1 up behind the deadline's call, a clearing that reaches both records opens at neither, and a judgment of every held record whatever its poll accepted opens at endpoint 0 and ends the put `Unknown`.
#[test]
fn two_endpoints_due_in_one_call_are_read_on_for_together_and_judged_each_by_its_own_record() {
    owners(0x2511, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        let sessions = scene.driver.session_generation(0);
        let object = payload(200_000, 1);
        let long = scene.submit(key(102), put_of(1, &object), &object, 5_000_000);
        for _ in 0..4 {
            scene.round();
        }
        for cell in &mut scene.cells {
            cell.silent = true;
        }
        for _ in 0..5 {
            scene.round();
        }
        let deadline_us = scene.now() + POLICY.silence_floor_us;
        let gets =
            [100, 101].map(|first| scene.submit(key(first), Request::Get, &[], 3 * ROUND_US));
        let waited = gets.map(|id| scene.end(id, 4).outcome);
        let up = Standing::Up {
            silence_us: Some(deadline_us),
        };
        assert_eq!(
            (waited, standings(&scene)),
            ([Outcome::Expired; 2], [up; 2]),
            "premise: each get's wait ended it and set its endpoint's deadline one floor past the one admission"
        );
        while scene.now() < deadline_us - ROUND_US {
            scene.round();
        }
        scene.cells[0].silent = false;
        scene.round();
        scene.cells[0].silent = true;
        let stood = [crowd(&scene, 0, 2), crowd(&scene, 1, 4)];
        assert!(
            stood[0] >= 2 && stood[1] == 0 && scene.now() == deadline_us,
            "premise: at the deadline's call at least two datagrams of slot 0's owner stand behind the dropped ones and none of slot 1's: {stood:?}"
        );
        let drawn = scene.driver.counters().received;
        scene.round();
        let opening = Standing::Opening {
            began_us: deadline_us,
        };
        let heard = Standing::Up { silence_us: None };
        assert_eq!(
            (standings(&scene), scene.driver.counters().received - drawn),
            ([heard, opening], 8),
            "both records behind the deadline's call, and the datagrams its two receive calls drew"
        );
        scene.cells[0].silent = false;
        let ended = scene.end(long, 5_000).outcome;
        assert_eq!(
            (ended, scene.driver.session_generation(0)),
            (Outcome::Published, sessions),
            "the put under way at slot 0 and the session generation of its endpoint"
        );
    });
}

/// What a case holds of endpoint 1 behind a call of the driver: its policy record, its row, its client's fetch counters, session and session counters, the earliest time its client names, and the GETs and the HELLOs that stood on its link toward its owner so far.
fn beside(scene: &Owners<'_>) -> impl PartialEq + std::fmt::Debug {
    let client = scene.driver.client_of(1);
    (
        scene.driver.record_of(1),
        scene.rows()[1],
        client.fetch_report(),
        client.observe(),
        client.session_report(),
        client.next_deadline_us(),
        (scene.cells[1].gets.len(), scene.cells[1].hellos.len()),
    )
}

/// The scene of one endpoint's reading on beside another endpoint, with endpoint 0's silence deadline `due` or with no silence at endpoint 0 at all. Both owners of the two-slot scene stall. A get of slot 1's key with a long deadline is under way at endpoint 1 through the whole scene. Where `due`, a get of slot 0's key ends by its wait and sets endpoint 0's deadline; a get of slot 1's key, admitted one round later, ends by its wait and sets endpoint 1's deadline one round behind that time. At the call of that first time four datagrams that do not parse stand on endpoint 0's link, and nothing on endpoint 1's. Returns, for that call and for the next, the datagrams the call drew, both standings behind it, and what [`beside`] holds of endpoint 1, as its debug text.
fn one_endpoint_reads_on(due: bool) -> [(u64, [Standing; 2], String); 2] {
    let mut turns = Vec::new();
    owners(0x2512, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        for cell in &mut scene.cells {
            cell.silent = true;
        }
        let under_way = scene.submit(key(103), Request::Get, &[], 400_000);
        scene.round();
        let first_us = scene.now() + POLICY.silence_floor_us;
        let first = due.then(|| scene.submit(key(100), Request::Get, &[], 3 * ROUND_US));
        scene.round();
        let second = scene.submit(key(101), Request::Get, &[], 3 * ROUND_US);
        let waited = scene.end(second, 4).outcome;
        let first = first.map(|id| scene.driver.take(id));
        assert!(
            waited == Outcome::Expired && first.is_none_or(|taken| matches!(taken, Taken::Done(_))),
            "premise: each short get's wait ended it"
        );
        while scene.now() < first_us {
            scene.round();
        }
        for _ in 0..4 {
            scene.cells[0].net.borrow_mut().inject(0, &UNPARSEABLE);
        }
        for _ in 0..2 {
            let drawn = scene.driver.counters().received;
            scene.round();
            let drawn = scene.driver.counters().received - drawn;
            turns.push((drawn, standings(&scene), format!("{:?}", beside(&scene))));
        }
        assert!(
            matches!(scene.driver.take(under_way), Taken::Pending),
            "premise: the get under way at endpoint 1 has no terminal behind both calls"
        );
    });
    turns.try_into().expect("two calls")
}

/// One endpoint's reading on leaves another endpoint as a call that read on for nobody leaves it. The scene runs twice, with endpoint 0's silence deadline due at one call and with no silence at endpoint 0, and endpoint 1's own deadline stands one round behind that call in both. With the deadline due, that call makes a further turn: it draws the four dropped datagrams of endpoint 0's link in two receive calls and opens at endpoint 0 at the deadline's time. With none due the call draws two. Endpoint 1 reads the same behind either call: its record, up under its own deadline and not judged, its row, its client's fetch counters, session and session counters, the time its client names, and the GETs and HELLOs its owner's link carried. One round later, in the call at its own deadline, endpoint 1 opens at that deadline's time in both runs, and reads the same again. A further turn that fired a retry of endpoint 1's get again at the one time, that judged every record with a silence deadline, or that spent a bound the two endpoints share, makes the two runs differ.
#[test]
fn one_endpoints_reading_on_leaves_the_other_endpoint_as_a_call_that_read_on_for_nobody() {
    let [due, none] = [true, false].map(one_endpoint_reads_on);
    let (first_us, second_us) = match (due[0].1, due[1].1) {
        (
            [
                Standing::Opening { began_us },
                Standing::Up {
                    silence_us: Some(second_us),
                },
            ],
            _,
        ) => (began_us, second_us),
        other => panic!(
            "behind the call at endpoint 0's deadline it holds an opening and endpoint 1 reads up under its own deadline: {other:?}"
        ),
    };
    let quiet = Standing::Up { silence_us: None };
    let waiting = Standing::Up {
        silence_us: Some(second_us),
    };
    let opening = |began_us| Standing::Opening { began_us };
    assert_eq!(
        (second_us, due[0].0, none[0].0, none[0].1),
        (first_us + ROUND_US, 4, 2, [quiet, waiting]),
        "endpoint 1's deadline one round behind endpoint 0's, the datagrams the call at endpoint 0's deadline drew with that deadline due and with none, and the standings behind it with none"
    );
    assert_eq!(
        (due[1].1, none[1].1),
        (
            [opening(first_us), opening(second_us)],
            [quiet, opening(second_us)]
        ),
        "one round later endpoint 1 opened in the call at its own deadline, with endpoint 0's silence and without"
    );
    assert_eq!(
        (&due[0].2, &due[1].2),
        (&none[0].2, &none[1].2),
        "what endpoint 1 holds behind each of the two calls, beside endpoint 0's reading on and beside no reading on"
    );
}

/// Takes every datagram that stands on endpoint 1's link toward the driver and that `keeps` names by its frame's kind, `None` for one whose header does not parse, off that link and adds it to `kept`, in arrival order.
fn withhold(
    scene: &Owners<'_>,
    kept: &mut Vec<(Option<Kind>, Vec<u8>)>,
    keeps: impl Fn(Option<Kind>) -> bool,
) {
    scene.cells[1].net.borrow_mut().retain(0, |bytes| {
        let kind = Message::decode(0, 0, 0, bytes)
            .header
            .map(|header| header.kind);
        let keep = keeps(kind);
        if keep {
            kept.push((kind, bytes.to_vec()));
        }
        !keep
    });
}

/// An activating READY that a further turn of a call draws activates its endpoint once, in that turn. Slot 0's owner of the two-slot scene falls silent, and a get of its key ends by its wait and sets endpoint 0's silence deadline. Endpoint 1's handshake stands pending through all of it: the case takes each READY of slot 1's owner off the link. At the deadline's call four datagrams that do not parse stand on endpoint 0's link, and two on endpoint 1's ahead of that READY. The scene's transport hands each receive two datagrams of each link and its bound is one further turn: the call's first turn draws four dropped datagrams, and the further turn draws two more of endpoint 0's and the READY. Behind that one call endpoint 1 reads up under its first session generation, endpoint 0 holds an opening that began at the deadline's time, and the call drew seven datagrams; a put of slot 1's key then ends `Published` under that generation. A further turn that polled with no reading of the engine's state before and behind its poll leaves endpoint 1 with an opening and no generation, and one that counted the activation again in the judgment reads two.
#[test]
fn an_activating_ready_that_a_further_turn_draws_activates_its_endpoint_once() {
    owners(0x2513, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        let mut readies = Vec::new();
        let ready = |kind| kind == Some(Kind::Ready);
        for _ in 0..400 {
            if scene.serves(0) {
                break;
            }
            scene.round();
            withhold(&scene, &mut readies, ready);
        }
        scene.cells[0].silent = true;
        let deadline_us = scene.now() + POLICY.silence_floor_us;
        let short = scene.submit(key(100), Request::Get, &[], 3 * ROUND_US);
        while scene.now() < deadline_us {
            scene.round();
            withhold(&scene, &mut readies, ready);
        }
        let waited = scene.driver.take(short);
        let up = Standing::Up {
            silence_us: Some(deadline_us),
        };
        let pending = Standing::Opening { began_us: 0 };
        assert!(
            matches!(waited, Taken::Done(ended) if ended.outcome == Outcome::Expired)
                && !readies.is_empty()
                && standings(&scene) == [up, pending]
                && scene.driver.session_generation(1) == 0,
            "premise: the get's wait set endpoint 0's deadline, and endpoint 1's first opening stands in flight with {} READYs of its owner kept off the link: {:?}",
            readies.len(),
            standings(&scene)
        );
        for _ in 0..4 {
            scene.cells[0].net.borrow_mut().inject(0, &UNPARSEABLE);
        }
        for bytes in [
            &UNPARSEABLE[..],
            &UNPARSEABLE[..],
            &readies[readies.len() - 1].1,
        ] {
            scene.cells[1].net.borrow_mut().inject(0, bytes);
        }
        let drawn = scene.driver.counters().received;
        scene.round();
        let opening = Standing::Opening {
            began_us: deadline_us,
        };
        let active = Standing::Up { silence_us: None };
        let row = scene.rows()[1];
        assert_eq!(
            (
                standings(&scene),
                scene.driver.session_generation(1),
                scene.driver.counters().received - drawn,
                (row.admitted, row.fault)
            ),
            ([opening, active], 1, 7, (true, None)),
            "both records behind the deadline's call, endpoint 1's session generation, the datagrams its two receive calls drew, and the verdict of the READY check in endpoint 1's row"
        );
        let put = scene.put(key(101), 1, b"behind the further lap's READY");
        assert_eq!(
            (
                put.outcome,
                put.endpoint,
                scene.driver.session_generation(1)
            ),
            (Outcome::Published, Some(1), 1),
            "a put of slot 1's key under the session that READY brought"
        );
    });
}

/// A reply and an INVALIDATED that a further turn of a call draws end their operations in that call, the get with the bytes the owner sent: a further turn is a whole turn, so its poll takes both frames, its step ends the get and its match ends the invalidate. Slot 1's owner of the two-slot scene holds an object. Slot 0's owner falls silent, and a get of its key ends by its wait and sets endpoint 0's silence deadline. Three rounds ahead of that deadline a get of the object's key and an invalidate of another key of slot 1 are submitted, and the case takes every datagram of slot 1's owner off the link. At the deadline's call four datagrams that do not parse stand on endpoint 0's link, and two on endpoint 1's ahead of the owner's first reply to the get and its INVALIDATED. The call's first turn draws four dropped datagrams; its further turn draws two more of endpoint 0's and the two frames. Behind that one call the get has ended `Complete` at endpoint 1 with the object's bytes, the invalidate `Acknowledged` at endpoint 1, no result counts as late, endpoint 0 holds an opening that began at the deadline's time, and the call drew eight datagrams. A call that read the frames and stepped no operation behind them leaves the get without a terminal behind the deadline's call, and one that copied the reply's bytes to another place ends it with other bytes.
#[test]
fn a_reply_and_an_invalidated_that_a_further_turn_draws_end_their_operations_in_that_call() {
    owners(0x2514, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        let published = scene.put(key(101), 1, b"read in a further lap").outcome;
        scene.cells[0].silent = true;
        let deadline_us = scene.now() + POLICY.silence_floor_us;
        let short = scene.submit(key(100), Request::Get, &[], 3 * ROUND_US);
        let waited = scene.end(short, 4).outcome;
        while scene.now() < deadline_us - 3 * ROUND_US {
            scene.round();
        }
        let get = scene.submit(key(101), Request::Get, &[], 400_000);
        let asked = Request::Invalidate { low: 1, high: 1 };
        let invalidate = scene.submit(key(103), asked, &[], 400_000);
        let mut answers = Vec::new();
        for _ in 0..3 {
            scene.round();
            withhold(&scene, &mut answers, |_| true);
        }
        let kinds: Vec<_> = answers.iter().map(|(kind, _)| *kind).collect();
        let invalidated = |kind: &Option<Kind>| *kind == Some(Kind::Invalidated);
        let answered = (
            kinds.iter().position(|kind| !invalidated(kind)),
            kinds.iter().position(invalidated),
        );
        let pending = [get, invalidate].map(|id| matches!(scene.driver.take(id), Taken::Pending));
        let up = Standing::Up {
            silence_us: Some(deadline_us),
        };
        assert_eq!(
            (published, waited, scene.now(), pending),
            (Outcome::Published, Outcome::Expired, deadline_us, [true; 2]),
            "premise: the object stands at slot 1, the get's wait set endpoint 0's deadline, whose call is next, and both operations are pending with the owner's datagrams kept off the link: {kinds:?}"
        );
        let (Some(reply), Some(invalidated)) = answered else {
            panic!(
                "premise: a reply to the get and an INVALIDATED were kept off the link: {kinds:?}"
            );
        };
        assert_eq!(standings(&scene)[0], up, "premise: endpoint 0's deadline");
        for _ in 0..4 {
            scene.cells[0].net.borrow_mut().inject(0, &UNPARSEABLE);
        }
        let first = [reply, invalidated];
        let rest = (0..answers.len()).filter(|at| !first.contains(at));
        for bytes in [&UNPARSEABLE[..]; 2] {
            scene.cells[1].net.borrow_mut().inject(0, bytes);
        }
        for at in first.into_iter().chain(rest) {
            scene.cells[1].net.borrow_mut().inject(0, &answers[at].1);
        }
        let (drawn, late) = (
            scene.driver.counters().received,
            scene.driver.counters().late_results,
        );
        scene.round();
        let taken = |scene: &mut Owners<'_>, id| match scene.driver.take(id) {
            Taken::Done(terminal) => Some((
                terminal.outcome,
                terminal.endpoint,
                terminal.bytes().to_vec(),
            )),
            _ => None,
        };
        let ended = [get, invalidate].map(|id| taken(&mut scene, id));
        let opening = Standing::Opening {
            began_us: deadline_us,
        };
        let object = b"read in a further lap".to_vec();
        assert_eq!(
            (
                ended,
                standings(&scene)[0],
                scene.driver.counters().received - drawn,
                scene.driver.counters().late_results - late
            ),
            (
                [
                    Some((Outcome::Complete, Some(1), object)),
                    Some((Outcome::Acknowledged, Some(1), vec![]))
                ],
                opening,
                8,
                0
            ),
            "the get with its bytes and the invalidate behind the deadline's call, endpoint 0's record, the datagrams its two receive calls drew, and the results counted late in it"
        );
    });
}

/// EACH IN THE TURN THAT ENDS THE ONE BEFORE, where that turn is a further turn of a call. Slot 0's owner of the two-slot scene falls silent, and a get of its key ends by its wait and sets endpoint 0's silence deadline. Three rounds ahead of that deadline two invalidates of one key and interval of slot 1 are submitted, the second with the time of the call behind the deadline's as its deadline: the first is sent, the second waits behind it, and the case takes every datagram of slot 1's owner off the link. At the deadline's call four datagrams that do not parse stand on endpoint 0's link, and two on endpoint 1's ahead of the INVALIDATED of the first. The call's first turn draws dropped datagrams alone and leaves the second unoffered behind the first. Its further turn draws the INVALIDATED: its match ends the first `Acknowledged` at endpoint 1, and its walk of the offers, behind that match, offers the second, whose INVALIDATE the transport takes at the deadline's time. A call that read the INVALIDATED and offered nothing behind it leaves the second unsent, and the next call's deadline step ends it with no INVALIDATE ever sent.
#[test]
fn the_second_of_two_equal_invalidates_leaves_in_the_further_turn_that_ends_the_first() {
    owners(0x2517, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        scene.cells[0].silent = true;
        let deadline_us = scene.now() + POLICY.silence_floor_us;
        let short = scene.submit(key(100), Request::Get, &[], 3 * ROUND_US);
        let waited = scene.end(short, 4).outcome;
        while scene.now() < deadline_us - 3 * ROUND_US {
            scene.round();
        }
        let asked = Request::Invalidate { low: 1, high: 1 };
        let first = scene.submit(key(103), asked, &[], 400_000);
        let second = scene.submit(key(103), asked, &[], deadline_us + ROUND_US - scene.now());
        let mut answers = Vec::new();
        for _ in 0..3 {
            scene.round();
            withhold(&scene, &mut answers, |_| true);
        }
        let invalidated = |(kind, _): &(Option<Kind>, Vec<u8>)| *kind == Some(Kind::Invalidated);
        let sent = [first, second].map(|id| scene.driver.admitted_us(id).is_some());
        let up = Standing::Up {
            silence_us: Some(deadline_us),
        };
        assert_eq!(
            (waited, scene.now(), sent, standings(&scene)[0]),
            (Outcome::Expired, deadline_us, [true, false], up),
            "premise: the get's wait set endpoint 0's deadline, whose call is next, the first invalidate was sent and the second waits behind it"
        );
        let Some(answer) = answers.iter().position(invalidated) else {
            panic!("premise: an INVALIDATED of the first invalidate was kept off the link");
        };
        for _ in 0..4 {
            scene.cells[0].net.borrow_mut().inject(0, &UNPARSEABLE);
        }
        for bytes in [&UNPARSEABLE[..], &UNPARSEABLE[..], &answers[answer].1] {
            scene.cells[1].net.borrow_mut().inject(0, bytes);
        }
        scene.round();
        let ended = match scene.driver.take(first) {
            Taken::Done(ended) => Some((ended.outcome, ended.endpoint)),
            _ => None,
        };
        assert_eq!(
            (
                ended,
                scene.driver.admitted_us(second),
                matches!(scene.driver.take(second), Taken::Pending)
            ),
            (
                Some((Outcome::Acknowledged, Some(1))),
                Some(deadline_us),
                true
            ),
            "behind the deadline's call: the first invalidate's ending, the time at which the transport took the second's INVALIDATE, and whether the second is pending"
        );
    });
}

/// The scene of an endpoint that is not due beside endpoint 0's reading, with endpoint 0's silence deadline `due` or with no silence at endpoint 0 at all. Both owners of the two-slot scene stall. Ahead of the call at endpoint 0's deadline a get and an invalidate of slot 1's keys are submitted, and in that call the transport takes no datagram, as a device whose send ring is full: the call's offers admit the get and leave the invalidate's INVALIDATE unsent. With no silence at endpoint 0 the case makes a second call at that call's time, as the call at a due deadline makes its further turn. In the next call the transport takes each datagram. Returns, for each of the two calls, each send call that the transport was offered for endpoint 1, in order, and what the case holds of endpoint 1: what [`beside`] names, the driver's refusal counts, and the request field of each INVALIDATE that reached its owner's link.
fn a_fresh_get_and_a_refused_invalidate_beside(due: bool) -> [(Vec<Call>, String); 2] {
    let mut calls = Vec::new();
    owners(0x2515, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        for cell in &mut scene.cells {
            cell.silent = true;
        }
        scene.round();
        let first_us = scene.now() + POLICY.silence_floor_us;
        let first = due.then(|| scene.submit(key(100), Request::Get, &[], 3 * ROUND_US));
        for _ in 0..4 {
            scene.round();
        }
        let first = first.map(|id| scene.driver.take(id));
        assert!(
            first.is_none_or(
                |taken| matches!(taken, Taken::Done(ended) if ended.outcome == Outcome::Expired)
            ),
            "premise: the short get's wait ended it"
        );
        while scene.now() < first_us {
            scene.round();
        }
        for _ in 0..4 {
            scene.cells[0].net.borrow_mut().inject(0, &UNPARSEABLE);
        }
        let get = scene.submit(key(101), Request::Get, &[], 400_000);
        let asked = Request::Invalidate { low: 1, high: 1 };
        let invalidate = scene.submit(key(103), asked, &[], 400_000);
        scene.driver.over(|mux| {
            mux.calls = Some(Vec::new());
            mux.room = Some(0);
        });
        for call in 0..2 {
            let drawn = scene.driver.counters().received;
            let at = scene.now();
            scene.round();
            // Two calls at one time, where no deadline makes the call's further turn.
            if call == 0 && !due {
                scene.driver.turn(at);
            }
            let offered = scene.driver.over(|mux| {
                mux.room = None;
                mux.calls.replace(Vec::new()).unwrap_or_default()
            });
            if call == 0 {
                let (first, drawn) = (
                    standings(&scene)[0],
                    scene.driver.counters().received - drawn,
                );
                let opening = Standing::Opening { began_us: first_us };
                let quiet = Standing::Up { silence_us: None };
                assert_eq!(
                    (first, drawn),
                    if due { (opening, 4) } else { (quiet, 4) },
                    "premise: endpoint 0's record behind the call at its deadline, and the datagrams that call's two turns drew, or the two calls at its time"
                );
            }
            let second = offered.into_iter().filter(|call| call.0 == 1).collect();
            let held = (
                beside(&scene),
                scene.driver.counters().refusals,
                &scene.cells[1].invalidates,
            );
            calls.push((second, format!("{held:?}")));
        }
        let pending = [get, invalidate].map(|id| matches!(scene.driver.take(id), Taken::Pending));
        assert_eq!(
            pending, [true; 2],
            "premise: neither operation has a terminal"
        );
    });
    calls.try_into().expect("two calls")
}

/// An endpoint that is not due, with a get that the deadline's call admits and an INVALIDATE that its transport refuses, is sent and offered in that call what two calls at one time send and offer it: a further turn of the call is a whole turn. In the call at endpoint 0's deadline the transport is offered three datagrams for endpoint 1 and takes none: the INVALIDATE of the first turn's offer, the GET that the further turn's poll hands over for the get the first turn admitted, and the INVALIDATE again, of the further turn's offer. Each send call for endpoint 1, its counters, its session's send sequence, the driver's refusal counts and the request field that the INVALIDATE bears once it leaves are the same with endpoint 0's deadline due and, with no silence at endpoint 0, behind two calls at that time, in that call and in the next. A call whose further turn sent or offered for endpoint 1 otherwise than a second call at that time differs in one of them.
#[test]
fn an_endpoint_that_is_not_due_is_sent_and_offered_in_the_deadlines_call_what_two_calls_at_one_time_send_and_offer()
 {
    let [due, none] = [true, false].map(a_fresh_get_and_a_refused_invalidate_beside);
    let refused: Call = (1, Some(Kind::Invalidate), 1, Answered::Took(0));
    let handed: Call = (1, Some(Kind::Get), 1, Answered::Took(0));
    assert_eq!(
        due[0].0,
        vec![refused, handed, refused],
        "the send calls for endpoint 1 in the call at endpoint 0's deadline, worked by hand: the first turn's offer of its INVALIDATE, the further turn's GET and that turn's offer of the INVALIDATE, of each of which the transport took none"
    );
    assert_eq!(
        due, none,
        "each send call for endpoint 1 and what the case holds of it behind each of the two calls, beside endpoint 0's reading and beside two calls at one time"
    );
}

/// A HOLDER that a further turn reads beside a waiting INVALIDATE has the invalidate offered in that turn, and the refusal for the route backs the endpoint off ahead of the judgment, as a second call at the deadline's time does. Slot 0's owner of the two-slot scene falls silent, and a get of its key ends by its wait and sets endpoint 0's silence deadline. At the deadline's call two datagrams that do not parse stand on endpoint 0's link ahead of a HOLDER of a later tenure of its shard, an invalidate of slot 0's key was submitted, and the transport takes no datagram in that call. The call's first turn draws the dropped datagrams, and its offers leave the INVALIDATE unsent and waiting. Its further turn draws the HOLDER, which raises the route above the session's tenure and is no accepted datagram, and offers the invalidate again: the engine refuses it for the route, which shows the policy an unrouted refusal, so endpoint 0's record leaves up for one opening time, and the invalidate, whose slot lists no other endpoint, ends `OwnerUnavailable`. No silence deadline stands due at that turn's last hand-off, so the call judges none and opens nothing: no HELLO leaves in it or in the next call. A call whose further turn offered nothing opens at the deadline's time with the invalidate still waiting.
#[test]
fn a_holder_that_a_further_turn_reads_beside_a_waiting_invalidate_has_it_offered_and_backs_the_endpoint_off()
 {
    owners(0x2516, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        scene.cells[0].silent = true;
        let deadline_us = scene.now() + POLICY.silence_floor_us;
        let short = scene.submit(key(100), Request::Get, &[], 3 * ROUND_US);
        let waited = scene.end(short, 4).outcome;
        while scene.now() < deadline_us {
            scene.round();
        }
        let Some(HighWater::Bound(tenure)) = scene.routes.route(shard(SHARDS[0])) else {
            panic!("premise: the route binds the session's tenure");
        };
        let later = Tenure {
            epoch: ActivatedEpoch::new(tenure.epoch.get() + 2).expect("an even epoch"),
            ..tenure
        };
        let holder = sealed_holder_of(shard(SHARDS[0]), later);
        for bytes in [&UNPARSEABLE[..], &UNPARSEABLE[..], &holder] {
            scene.cells[0].net.borrow_mut().inject(0, bytes);
        }
        let asked = Request::Invalidate { low: 1, high: 1 };
        let waiting = scene.submit(key(102), asked, &[], 400_000);
        scene.driver.over(|mux| mux.room = Some(0));
        let (drawn, listed) = (
            scene.driver.counters().received,
            scene.cells[0].hellos.len(),
        );
        scene.round();
        scene.driver.over(|mux| mux.room = None);
        let backed_off = Standing::Down {
            next_open_us: deadline_us + OPEN_US,
        };
        let offered = match scene.driver.take(waiting) {
            Taken::Done(ended) => Some(ended.outcome),
            _ => None,
        };
        assert_eq!(
            (
                waited,
                scene.routes.binds(shard(SHARDS[0]), tenure),
                standings(&scene)[0],
                scene.driver.counters().received - drawn,
                offered,
                scene.cells[0].hellos.len() - listed
            ),
            (
                Outcome::Expired,
                false,
                backed_off,
                3,
                Some(Outcome::OwnerUnavailable),
                0
            ),
            "the short get, whether the route still binds the session's tenure, endpoint 0's record behind the deadline's call, the datagrams its two receive calls drew, how the invalidate ended, and the HELLOs that left in it"
        );
        scene.round();
        assert_eq!(
            scene.cells[0].hellos.len() - listed,
            0,
            "no HELLO left in the next call: the record waits out its opening time"
        );
    });
}

/// A sent invalidate whose session a further turn withholds ends `Failed` in that call, and its endpoint's record leaves up. Both owners of the two-slot scene fall silent. A get of slot 0's key ends by its wait and sets endpoint 0's silence deadline, and an invalidate of slot 1's key is sent and stays unanswered; endpoint 1 reads up with no deadline. At the deadline's call four datagrams that do not parse stand on endpoint 0's link, and two on endpoint 1's ahead of a HOLDER of a later tenure of its shard. The call's own receive draws four dropped datagrams; its further turn draws two more of endpoint 0's and the HOLDER, which raises the route above the session's tenure, so endpoint 1's client withholds its session. the further turn ends the sent invalidate `Failed`, an ending of the driver's own that names no endpoint, and that ending shows the policy a lost session, which opens at once: endpoint 1 holds an opening that began at the call's time, with no silence deadline of its own. Endpoint 0 opens by the judgment. A further turn that kept no word of a withheld session leaves the invalidate pending behind the call and endpoint 1 up.
#[test]
fn a_sent_invalidate_whose_session_a_further_turn_withholds_ends_failed_in_that_call() {
    owners(0x251A, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        for cell in &mut scene.cells {
            cell.silent = true;
        }
        let deadline_us = scene.now() + POLICY.silence_floor_us;
        let short = scene.submit(key(100), Request::Get, &[], 3 * ROUND_US);
        let asked = Request::Invalidate { low: 1, high: 1 };
        let sent = scene.submit(key(103), asked, &[], 400_000);
        let waited = scene.end(short, 4).outcome;
        while scene.now() < deadline_us {
            scene.round();
        }
        let due = Standing::Up {
            silence_us: Some(deadline_us),
        };
        let quiet = Standing::Up { silence_us: None };
        assert_eq!(
            (
                waited,
                standings(&scene),
                scene.cells[1].invalidates.len(),
                matches!(scene.driver.take(sent), Taken::Pending)
            ),
            (Outcome::Expired, [due, quiet], 1, true),
            "premise: the get's wait set endpoint 0's deadline, endpoint 1 reads up with none, and the invalidate's one INVALIDATE left and is unanswered"
        );
        let Some(HighWater::Bound(tenure)) = scene.routes.route(shard(SHARDS[1])) else {
            panic!("premise: the route binds the session's tenure");
        };
        let later = Tenure {
            epoch: ActivatedEpoch::new(tenure.epoch.get() + 2).expect("an even epoch"),
            ..tenure
        };
        let holder = sealed_holder_of(shard(SHARDS[1]), later);
        for _ in 0..4 {
            scene.cells[0].net.borrow_mut().inject(0, &UNPARSEABLE);
        }
        for bytes in [&UNPARSEABLE[..], &UNPARSEABLE[..], &holder] {
            scene.cells[1].net.borrow_mut().inject(0, bytes);
        }
        let drawn = scene.driver.counters().received;
        scene.round();
        let ended = match scene.driver.take(sent) {
            Taken::Done(terminal) => Some((terminal.outcome, terminal.endpoint)),
            _ => None,
        };
        let opening = Standing::Opening {
            began_us: deadline_us,
        };
        assert_eq!(
            (
                ended,
                scene.routes.binds(shard(SHARDS[1]), tenure),
                standings(&scene),
                scene.driver.counters().received - drawn
            ),
            (Some((Outcome::Failed, None)), false, [opening; 2], 7),
            "the sent invalidate behind the deadline's call, whether the route still binds its session's tenure, both records, and the datagrams the call's two receive calls drew"
        );
    });
}

/// Two endpoints due in one call are read on for until neither is due, each cleared by the further turn that draws its own owner's datagram. Both owners of the two-slot scene stall with a long get under way at each, and one short get of each slot's key ends by its wait: both records read up under one silence deadline. Both owners take one turn a round ahead of that deadline. At the deadline's call two datagrams that do not parse stand on endpoint 0's link ahead of its owner's, and four on endpoint 1's, and the transport reports a ring of eight. The call's own receive draws four dropped datagrams; its first further turn draws endpoint 0's owner's datagram, which clears that deadline, and two dropped ones of endpoint 1's; its second further turn draws endpoint 1's owner's datagram, which clears the other. Three receive calls, and both records read up with no deadline. A reading that ends where any due endpoint was heard judges endpoint 1 behind the first further turn and opens there.
#[test]
fn two_endpoints_due_in_one_call_are_each_cleared_by_the_turn_that_draws_its_owners_datagram() {
    owners(0x2517, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        for cell in &mut scene.cells {
            cell.silent = true;
        }
        let long = [102, 103].map(|first| scene.submit(key(first), Request::Get, &[], 400_000));
        scene.round();
        let deadline_us = scene.now() + POLICY.silence_floor_us;
        let gets =
            [100, 101].map(|first| scene.submit(key(first), Request::Get, &[], 3 * ROUND_US));
        let waited = gets.map(|id| scene.end(id, 4).outcome);
        let up = Standing::Up {
            silence_us: Some(deadline_us),
        };
        assert_eq!(
            (waited, standings(&scene)),
            ([Outcome::Expired; 2], [up; 2]),
            "premise: each short get's wait ended it and set its endpoint's deadline one floor past the one admission"
        );
        while scene.now() < deadline_us - ROUND_US {
            scene.round();
        }
        for cell in &mut scene.cells {
            cell.silent = false;
        }
        scene.round();
        for cell in &mut scene.cells {
            cell.silent = true;
        }
        let stood = [crowd(&scene, 0, 2), crowd(&scene, 1, 4)];
        assert!(
            stood[0] >= 1 && stood[1] >= 1 && scene.now() == deadline_us,
            "premise: at the deadline's call a datagram of each owner stands behind the dropped ones: {stood:?}"
        );
        let receives = scene.driver.over(|mux| {
            mux.ring = Some(8);
            mux.receives
        });
        scene.round();
        let heard = Standing::Up { silence_us: None };
        assert_eq!(
            (
                standings(&scene),
                scene.driver.over(|mux| mux.receives) - receives
            ),
            ([heard; 2], 3),
            "both records behind the deadline's call, and the receive calls it made"
        );
        let _ = long;
    });
}

/// An endpoint whose silence deadline comes due one call behind another endpoint's is read on for in its own call. Both owners of the two-slot scene stall with a get under way at endpoint 1, and a short get of each slot's key ends by its wait, endpoint 1's admitted one round behind endpoint 0's. The call at endpoint 0's deadline reads on over dropped datagrams and opens there. In that round slot 1's owner takes its one turn, so at the next call, which is the one at endpoint 1's deadline, its datagrams stand on its link behind two that do not parse. That call's own receive draws the two dropped datagrams, and its further turn draws the owner's, which clears endpoint 1's deadline: two receive calls, and endpoint 1 reads up with no deadline. A reading that the call before spent, or that is made for the first due endpoint of a history alone, judges endpoint 1 behind one receive and opens over its owner.
#[test]
fn an_endpoint_due_one_call_behind_another_is_read_on_for_in_its_own_call() {
    owners(0x2518, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        for cell in &mut scene.cells {
            cell.silent = true;
        }
        let under_way = scene.submit(key(103), Request::Get, &[], 400_000);
        scene.round();
        let first_us = scene.now() + POLICY.silence_floor_us;
        let first = scene.submit(key(100), Request::Get, &[], 3 * ROUND_US);
        scene.round();
        let second = scene.submit(key(101), Request::Get, &[], 3 * ROUND_US);
        let waited = scene.end(second, 4).outcome;
        assert!(
            waited == Outcome::Expired && matches!(scene.driver.take(first), Taken::Done(_)),
            "premise: each short get's wait ended it"
        );
        while scene.now() < first_us {
            scene.round();
        }
        for _ in 0..4 {
            scene.cells[0].net.borrow_mut().inject(0, &UNPARSEABLE);
        }
        scene.cells[1].silent = false;
        scene.round();
        scene.cells[1].silent = true;
        let stood = crowd(&scene, 1, 2);
        let second_us = first_us + ROUND_US;
        let opening = Standing::Opening { began_us: first_us };
        let waiting = Standing::Up {
            silence_us: Some(second_us),
        };
        assert_eq!(
            (standings(&scene), scene.now(), stood > 0),
            ([opening, waiting], second_us, true),
            "premise: endpoint 0 opened in the call at its deadline, the next call is the one at endpoint 1's, and a datagram of slot 1's owner stands behind the dropped ones"
        );
        let receives = scene.driver.over(|mux| mux.receives);
        scene.round();
        assert_eq!(
            (
                standings(&scene)[1],
                scene.driver.over(|mux| mux.receives) - receives
            ),
            (Standing::Up { silence_us: None }, 2),
            "endpoint 1's record behind the call at its own deadline, and the receive calls that call made"
        );
        let _ = under_way;
    });
}

/// More INVALIDATED frames than an engine keeps between two reads are matched over the further turns of one call. Slot 0's owner of the two-slot scene falls silent, and a get of its key ends by its wait and sets endpoint 0's silence deadline. Sixty-eight invalidates of slot 1's keys are sent and acknowledged by its owner, and the case takes each INVALIDATED off the link. At the deadline's call the sixty-eight stand on endpoint 1's link, and the transport reports a ring of twice as many. The call's own receive draws two of them and each further turn two more, sixty-six over the further turns, above the 64 an engine keeps. Each further turn matches what its receive brought, so behind that one call every invalidate has ended `Acknowledged` at endpoint 1 and no result counts as late; the last further turn draws nothing, and the call opens at endpoint 0 at the deadline's time. A reading that matched the INVALIDATED frames once, behind its last further turn, finds 64 of the further turns' sixty-six and leaves two invalidates without a terminal.
#[test]
fn more_invalidated_frames_than_an_engine_keeps_are_matched_over_the_turns_of_one_call() {
    const ASKED: usize = 68;
    owners_of(ASKED as u32 + 4, 0x2519, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        scene.cells[0].silent = true;
        let deadline_us = scene.now() + POLICY.silence_floor_us;
        let short = scene.submit(key(100), Request::Get, &[], 3 * ROUND_US);
        let asked = Request::Invalidate { low: 1, high: 1 };
        let invalidates: Vec<_> = (0..ASKED)
            .map(|at| scene.submit(key(101 + 2 * at as u8), asked, &[], 2_000_000))
            .collect();
        let mut answers = Vec::new();
        while scene.now() < deadline_us {
            scene.round();
            withhold(&scene, &mut answers, |kind| kind == Some(Kind::Invalidated));
        }
        let up = Standing::Up {
            silence_us: Some(deadline_us),
        };
        let waited = matches!(scene.driver.take(short), Taken::Done(ended) if ended.outcome == Outcome::Expired);
        assert_eq!(
            (waited, standings(&scene)[0], answers.len()),
            (true, up, ASKED),
            "premise: the get's wait set endpoint 0's deadline, whose call is next, and an INVALIDATED of each invalidate was kept off the link"
        );
        for (_, bytes) in &answers {
            scene.cells[1].net.borrow_mut().inject(0, bytes);
        }
        scene.driver.over(|mux| mux.ring = Some(2 * ASKED as u32));
        let (late, drawn) = (
            scene.driver.counters().late_results,
            scene.driver.counters().received,
        );
        scene.round();
        let acknowledged = invalidates
            .iter()
            .filter(|id| matches!(scene.driver.take(**id), Taken::Done(ended) if ended.outcome == Outcome::Acknowledged && ended.endpoint == Some(1)))
            .count();
        let opening = Standing::Opening {
            began_us: deadline_us,
        };
        assert_eq!(
            (
                acknowledged,
                scene.driver.counters().late_results - late,
                scene.driver.counters().received - drawn,
                standings(&scene)[0]
            ),
            (ASKED, 0, ASKED as u64, opening),
            "the invalidates acknowledged behind the deadline's call, the results counted late in it, the datagrams it drew, and endpoint 0's record"
        );
    });
}

/// The rounds the history of THE ROWS' WORD runs beside its dark endpoint: three openings of the fixtures' client, each [`OPEN_US`] long, with the backoffs of one and of two opening times between them.
const DARK_ROUNDS: u64 = 7 * OPEN_US / ROUND_US;

/// The rounds the history of THE ROWS' WORD runs behind both owners' READYs with no request.
const IDLE_ROUNDS: u64 = 200;

/// The history of THE ROWS' WORD over the two-slot scene. Slot 0's owner serves and slot 1's endpoint stays dark for [`DARK_ROUNDS`] rounds, in which its client opens, fails and opens again under the session policy; then slot 1's owner starts, both serve, and the scene runs [`IDLE_ROUNDS`] rounds with no request.
///
/// Each round's check, [`rows_kept`], holds the rows to the turn before's wherever the word read false. The history holds the other half. Beside the dark endpoint the word reads false in every turn that left the standing of that endpoint's policy record as it found it, which is every turn in which the policy decided no action and the opening did not fail; in those turns the endpoint's state reads `Opening` or `Failed`, so each of them showed the policy a signal. Behind the READYs it reads false in every idle turn.
fn the_rows_word_history() {
    owners(0x2511, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.until(400, "slot 0's owner serves", |scene| scene.serves(0));
        let standing =
            |scene: &Owners<'_>| std::mem::discriminant(&scene.driver.record_of(1).standing);
        // The turns that decided no action, by the dark endpoint's state behind them: opening, and failed.
        let mut quiet = [0_u64; 2];
        for _ in 0..DARK_ROUNDS {
            let stood = standing(&scene);
            scene.round();
            if standing(&scene) != stood {
                continue;
            }
            let state = scene.rows[1].session.state;
            assert!(
                !scene.changed,
                "the word read true in a turn that decided no action, beside the state {state:?}"
            );
            quiet[0] += u64::from(state == SessionState::Opening);
            quiet[1] += u64::from(state == SessionState::Failed);
        }
        assert!(
            quiet.iter().all(|&turns| turns > 2 * OPEN_US / ROUND_US),
            "the dark endpoint was shown opening and failed in {quiet:?} turns that decided no action"
        );
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        for round in 0..IDLE_ROUNDS {
            scene.round();
            assert!(!scene.changed, "the word read true in idle round {round}");
        }
    });
}

/// THE ROWS' WORD reads false beside a dark endpoint in each turn that neither decides an action nor ends an opening, and in each idle turn behind the READYs. The case rejects a word that is set at every signal the session policy is shown, which reads true in every turn beside a dark endpoint, and one that a turn's receive or its passed time sets.
#[test]
fn the_rows_word_reads_false_beside_a_dark_endpoint_and_in_each_idle_turn() {
    the_rows_word_history();
}

/// The control: a poll that sets no word leaves a row that it changed under a word that reads false, and the round's check of the rows fails.
#[test]
#[should_panic(expected = "a row changed under a word that read false")]
fn negative_control_a_poll_that_sets_no_word_changes_a_row_under_a_word_that_reads_false() {
    let _planted = plant(Plant::PollUnmarked);
    the_rows_word_history();
}

/// One slot of two endpoints under shard 7, and beside it a slot of one endpoint under shard 9.
fn a_pair_and_one() -> [Slot<'static>; 2] {
    [
        Slot {
            shard: shard(SHARDS[0]),
            endpoints: &[0, 1],
        },
        Slot {
            shard: shard(SHARDS[1]),
            endpoints: &[2],
        },
    ]
}

/// Whether the policy's record of `endpoint` reads down.
fn down(scene: &Owners<'_>, endpoint: usize) -> Option<u64> {
    match scene.driver.record_of(endpoint).standing {
        Standing::Down { next_open_us } => Some(next_open_us),
        Standing::Opening { .. } | Standing::Up { .. } => None,
    }
}

/// The takeover with the former owner still answering. Slot 0 lists the owner and a standby; the standby's address is dark while the owner serves, so its openings fail and its backoff stands above one opening time. The standby then starts under a higher tenure of the slot's shard, and the former owner goes on answering. While the standby's opening is in flight, a get of a 200,000-byte object (`get`) and a put of one (`put`) are sent to the former owner. The standby's READY raises the shared route above the former owner's tenure: the get its session held ends `Failed` and the put `Unknown`, each by no endpoint, and neither is sent again, so the get's key reaches the standby in no frame and the put leaves under one request field, toward the former owner alone. The slot's next put is refused unsent by the former owner's client, goes to the standby and ends `Published` by it, with no frame of its key toward the former owner, and its get returns its bytes.
fn the_takeover(get: bool, put: bool) {
    owners(0x7A4E, &a_pair_and_one()[..1], 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.until(400, "the owner serves", |scene| scene.serves(0));
        let object = payload(200_000, 1);
        let stored = scene.put(key(100), 1, &object);
        assert_eq!(
            (stored.outcome, stored.endpoint),
            (Outcome::Published, Some(0))
        );
        scene.until(4_000, "the standby's openings fail twice", |scene| {
            scene.driver.record_of(1).failed >= 2 && down(scene, 1).is_some()
        });
        scene.launch(1, (SHARDS[0], 2, 0));
        scene.until(4_000, "the standby's next opening", |scene| {
            down(scene, 1).is_none()
        });
        let flying_get = get.then(|| scene.submit(key(100), Request::Get, &[], 400_000));
        let flying_put = put.then(|| scene.submit(key(102), put_of(1, &object), &object, 400_000));
        scene.until(400, "the standby's READY", |scene| scene.serves(1));
        assert!(
            scene.serves(0),
            "the former owner's session was not left as it stood"
        );
        // The observer reads each session's tenure as its READY declared it: the former owner's generation 1 and the standby's 2.
        let generation =
            |row: &PeerRow| (row.session.active).map(|active| active.tenure.generation.get());
        let rows = scene.rows();
        assert_eq!(
            [generation(&rows[0]), generation(&rows[1])],
            [Some(1), Some(2)],
            "the tenures the observer reads"
        );
        if let Some(flying) = flying_get {
            let ended = scene.end(flying, 400);
            assert_eq!(
                (ended.outcome, ended.endpoint),
                (Outcome::Failed, None),
                "the get in flight at the takeover"
            );
        }
        let moved = flying_put.map(|flying| scene.end(flying, 400));
        let next = scene.put(key(104), 1, b"behind the takeover");
        assert_eq!(
            (next.outcome, next.endpoint),
            (Outcome::Published, Some(1)),
            "the slot's next put"
        );
        assert!(
            !scene.cells[0].keys.contains(&key(104)),
            "a frame of the next put reached the former owner"
        );
        let read = scene.submit(key(104), Request::Get, &[], 400_000);
        let read = scene.end(read, 400);
        assert_eq!((read.outcome, read.endpoint), (Outcome::Complete, Some(1)));
        assert_eq!(read.bytes(), b"behind the takeover");
        // What left for the requests in flight at the takeover is read here, behind the turns of the slot's next put and its get, so a request sent again in a later turn shows as one sent at once does.
        if get {
            assert!(
                !scene.cells[1].keys.contains(&key(100)),
                "the get in flight at the takeover was sent to the standby"
            );
        }
        if let Some(ended) = moved {
            let begun = |cell: &Cell<'_>| {
                cell.begins
                    .iter()
                    .filter(|begin| begin.0 == key(102))
                    .count()
            };
            assert_eq!(
                (begun(&scene.cells[0]), begun(&scene.cells[1])),
                (1, 0),
                "the put in flight at the takeover left under another count of request fields"
            );
            assert_eq!((ended.outcome, ended.endpoint), (Outcome::Unknown, None));
        }
    });
}

#[test]
fn a_standbys_ready_at_a_higher_tenure_takes_the_slots_next_request_while_the_former_owner_answers()
{
    the_takeover(true, true);
}

/// The control: a request its endpoint's session ended is offered to the slot's next endpoint, so the get that was sent to the former owner is sent to the standby too and ends by the standby's answer.
#[test]
#[should_panic(expected = "the get in flight at the takeover")]
fn negative_control_a_request_offered_again_after_a_send_reaches_a_second_endpoint() {
    let _planted = plant(Plant::OfferedAgain);
    the_takeover(true, false);
}

/// The control: the same slot move for a put sends it under a second request field, toward the standby.
#[test]
#[should_panic(expected = "the put in flight at the takeover left under another count")]
fn negative_control_a_slot_move_that_sends_the_put_again_begins_it_twice() {
    let _planted = plant(Plant::OfferedAgain);
    the_takeover(false, true);
}

/// A slot whose first endpoint is dark from the start serves through its second. No owner ever stands at endpoint 0, so its client holds no session and refuses each request for no session with nothing sent; the walk passes each to endpoint 1, whose owner serves the put, the get and the invalidate, and no request frame is in flight toward endpoint 0. A walk that ends a request at the first refusal for no session, as a driver of one endpoint does, ends each `OwnerUnavailable` here.
#[test]
fn a_slot_whose_first_endpoint_is_dark_serves_through_its_second() {
    owners(0xDA2C, &a_pair_and_one()[..1], 2, 1, |mut scene| {
        scene.launch(1, (SHARDS[0], 1, 0));
        scene.until(400, "the second endpoint serves", |scene| scene.serves(1));
        let bytes = [0x5D; 300];
        let ended = serve(&mut scene, key(100), &bytes);
        let outcomes = ended
            .each_ref()
            .map(|ended| (ended.outcome, ended.endpoint));
        let expected = [Outcome::Published, Outcome::Complete, Outcome::Acknowledged];
        assert_eq!(outcomes, expected.map(|outcome| (outcome, Some(1))));
        assert_eq!(ended[1].bytes(), bytes);
        assert!(
            scene.cells[0].keys.is_empty(),
            "a request frame was in flight toward the dark endpoint"
        );
        assert_eq!(scene.cells[1].keys, BTreeSet::from([key(100)]));
    });
}

/// Spent request numbers pass an invalidate on, as any refusal with nothing sent does. Slot 0 lists endpoints 0 and 1, and an owner stands at each under one tenure of the slot's shard, so both clients hold a session the slot's route admits: a deployment gives a tenure to one host, and the scene holds the walk alone. The count of invalidate request fields of endpoint 0's client stands at its last value, `u64::MAX`. An invalidate is admitted in the turn that offers it, its one INVALIDATE leaves toward endpoint 1 and none toward endpoint 0, and endpoint 1's owner acknowledges it. Endpoint 0's policy record stands as it stood: its client's refusal shows the session policy nothing. A walk that ended the invalidate at the first endpoint's refusal, as a driver of one endpoint does, would end it `OwnerUnavailable`.
#[test]
fn an_invalidate_whose_first_endpoint_spent_its_request_numbers_is_sent_by_the_next() {
    owners(0x5BE2, &one_slot(&[0, 1]), 2, 2, |mut scene| {
        let tenured = (SHARDS[0], 1, 0);
        scene.launch(0, tenured);
        scene.launch_as(1, tenured, attachment(0, tenured));
        scene.until(400, "both endpoints serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        scene.driver.client_mut().seed_invalidate_request(u64::MAX);
        let (before, now) = (scene.driver.record_of(0), scene.now());
        assert!(before.up(), "premise: the first endpoint's record reads up");
        let asked = Request::Invalidate { low: 1, high: 1 };
        let id = scene.submit(key(100), asked, &[], 400_000);
        scene.round();
        assert_eq!(
            scene.driver.admitted_us(id),
            Some(now),
            "the next endpoint admits it in the turn that offers it"
        );
        let sent = |endpoint: usize| scene.cells[endpoint].invalidates.len();
        assert_eq!(
            (sent(0), sent(1)),
            (0, 1),
            "the one INVALIDATE leaves toward the next endpoint alone"
        );
        let ended = scene.end(id, 400);
        assert_eq!(
            (ended.outcome, ended.endpoint),
            (Outcome::Acknowledged, Some(1))
        );
        assert_eq!(
            scene.driver.record_of(0),
            before,
            "the spent request numbers show the first endpoint's policy nothing"
        );
    });
}

/// Spent request numbers at a slot's serving endpoint end each invalidate that its standby refuses. Slot 0 lists endpoints 0 and 1. Endpoint 1's owner serves first, under the slot's first tenure; endpoint 0's owner then takes the slot under the second, so endpoint 1's record reads up over a deposed session, as a standby's does where a tenure is one host's. The count of invalidate request fields of endpoint 0's client stands at its last value, `u64::MAX`. Two invalidates of two keys are submitted together. The turn behind them offers each to endpoint 0, whose client refuses it with nothing sent, and then to endpoint 1, whose client refuses it for no route; past the slot's last endpoint each ends `OwnerUnavailable` in that turn, never admitted and decided by no endpoint, with its one terminal, and no INVALIDATE leaves toward either endpoint. Endpoint 0's policy record stands as it stood, and endpoint 1's reads down for one opening time: the standby's refusal is shown to its policy as any offer's is, and the refusal for spent request numbers shows the serving endpoint's policy nothing. A walk that leaves an invalidate waiting at the endpoint that refuses it behind the spent request numbers writes no terminal in that turn, and a walk that shows no policy a refusal behind them leaves endpoint 1's record up; each sends the invalidate where the second endpoint serves under the first's tenure, as the right walk does.
#[test]
fn each_invalidate_refused_for_spent_request_numbers_ends_owner_unavailable_past_a_deposed_second_endpoint()
 {
    owners(0x5BE4, &one_slot(&[0, 1]), 2, 2, |mut scene| {
        scene.launch(1, (SHARDS[0], 1, 0));
        scene.until(400, "the first owner serves", |scene| scene.serves(1));
        scene.launch(0, (SHARDS[0], 2, 0));
        scene.until(2_000, "the second owner's READY", |scene| scene.serves(0));
        assert_eq!(
            (
                scene.driver.record_of(1).standing,
                tenure_of(&scene, 1),
                bound(&scene)
            ),
            (Standing::Up { silence_us: None }, Some(1), Some(2)),
            "premise: the second endpoint reads up over a deposed session"
        );
        scene.driver.client_mut().seed_invalidate_request(u64::MAX);
        let (before, now) = (scene.driver.record_of(0), scene.now());
        assert!(before.up(), "premise: the first endpoint's record reads up");
        let asked = Request::Invalidate { low: 1, high: 1 };
        let ids = [100, 101].map(|n| scene.submit(key(n), asked, &[], 400_000));
        scene.round();
        for id in ids {
            let Taken::Done(ended) = scene.driver.take(id) else {
                panic!(
                    "an invalidate that both endpoints refused outlived the turn that offered it"
                );
            };
            assert_eq!(
                (
                    ended.outcome,
                    ended.admitted_us,
                    ended.endpoint,
                    ended.decided_us
                ),
                (Outcome::OwnerUnavailable, None, None, now),
                "the invalidate that both endpoints refused"
            );
            assert_eq!(scene.driver.take(id), Taken::Gone, "its one terminal");
        }
        let sent = |endpoint: usize| scene.cells[endpoint].invalidates.len();
        assert_eq!(
            (sent(0), sent(1)),
            (0, 0),
            "an INVALIDATE left toward an endpoint that refused it"
        );
        assert_eq!(
            scene.driver.record_of(0),
            before,
            "the spent request numbers show the first endpoint's policy nothing"
        );
        assert_eq!(
            scene.driver.record_of(1).standing,
            Standing::Down {
                next_open_us: now + OPEN_US
            },
            "the second endpoint's refusal for no route is shown to its policy"
        );
    });
}

/// A get that both endpoints of its slot refuse for no session counts once. Slot 0 lists endpoints 0 and 1 and no owner stands at either, so neither client holds a session. The first turn offers the get to endpoint 0, whose client refuses it for no session, then to endpoint 1, whose client refuses it alike, and past the slot's last endpoint it ends `OwnerUnavailable`. Each client counts its own refused offer, and the driver counts the one get once, at the first endpoint that refused it. A count summed over the clients, or a mark the get lost where the walk moved it, reads two.
#[test]
fn a_get_that_both_endpoints_of_its_slot_refuse_for_no_session_counts_once() {
    owners(0xC0A7, &one_slot(&[0, 1]), 2, 0, |mut scene| {
        let get = scene.submit(key(100), Request::Get, &[], 400_000);
        let ended = scene.end(get, 1);
        assert_eq!(
            (ended.outcome, ended.admitted_us),
            (Outcome::OwnerUnavailable, None),
            "premise: the walk passed both endpoints, each of which refused the get"
        );
        assert_eq!(
            [0, 1].map(|at| scene.driver.client_of(at).refusals().no_session),
            [1, 1],
            "premise: each endpoint's own client counted its one refused offer"
        );
        assert_eq!(
            scene.driver.counters().refusals.no_session,
            1,
            "the one get, once for no session"
        );
    });
}

/// A get refused for one cause, then for another, then for the first again counts once under each. Slot 0 lists endpoint 1 ahead of endpoint 0. No owner stands at endpoint 1; endpoint 0's owner serves and then takes no turn, and four gets hold every request its engine admits. A fifth get passes endpoint 1, whose client refuses it for no session, and waits at endpoint 0, whose engine refuses it for receive room in that turn and in the next. Endpoint 0's session is then ended as a spent send sequence ends it: the next turn has endpoint 0's client refuse the get for no session, and past the slot's last endpoint it ends `OwnerUnavailable`. Each client counts its own refused offer for no session, and the driver counts the get once for no session and once for receive room. A mark that is set in the place of added forgets the first cause at the second, and the driver counts the get twice for no session.
#[test]
fn a_get_refused_for_a_cause_again_behind_another_cause_counts_once_under_each() {
    owners(0x570D, &one_slot(&[1, 0]), 2, 1, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.until(400, "endpoint 0's owner serves", |scene| scene.serves(0));
        scene.cells[0].silent = true;
        let held: [OperationId; 4] =
            std::array::from_fn(|_| scene.submit(key(100), Request::Get, &[], 400_000));
        scene.round();
        assert!(
            (held.iter()).all(|id| scene.driver.admitted_us(*id).is_some()),
            "premise: endpoint 0's engine admitted four gets"
        );
        // The clients' own refused offers for no session at endpoint 1 and at endpoint 0 and for receive room at endpoint 0, then the driver's refused gets for no session and for receive room.
        let refused = |scene: &Owners<'_>| {
            let (first, second) = (scene.driver.client_of(1), scene.driver.client_of(0));
            let counted = scene.driver.counters().refusals;
            [
                first.refusals().no_session,
                second.refusals().no_session,
                second.refusals().receive_pressure,
                counted.no_session,
                counted.receive_pressure,
            ]
        };
        let before = refused(&scene);
        let since = |scene: &Owners<'_>| {
            let now = refused(scene);
            std::array::from_fn::<u64, 5, _>(|at| now[at] - before[at])
        };
        let get = scene.submit(key(100), Request::Get, &[], 400_000);
        scene.round();
        scene.round();
        assert_eq!(
            (scene.driver.admitted_us(get), since(&scene)),
            (None, [1, 0, 2, 1, 1]),
            "premise: endpoint 1 refused the get for no session, and endpoint 0 for receive room in two turns"
        );
        spend_the_session_of_endpoint_0(&mut scene);
        let ended = scene.end(get, 1);
        assert_eq!(
            (ended.outcome, ended.admitted_us),
            (Outcome::OwnerUnavailable, None)
        );
        assert_eq!(
            since(&scene),
            [1, 1, 2, 1, 1],
            "endpoint 0 refused the get for no session as well, and the driver counts it once under each cause"
        );
    });
}

/// A refusal for room at one endpoint stops no offer to another. Two slots list one endpoint each, and both owners serve. Slot 0's owner then takes no turn, and four gets of slot 0's key are admitted at endpoint 0, which is every request its engine holds. A fifth get of slot 0's key and a get of slot 1's key are submitted in that order. The turn behind them leaves the fifth waiting, refused for room at endpoint 0, and admits the other at endpoint 1, whose engine holds nothing; it ends `Missing` by endpoint 1. One stop for a whole pass, set by endpoint 0's refusal, leaves the get of slot 1 waiting.
#[test]
fn a_get_refused_for_room_at_one_endpoint_stops_no_offer_to_another() {
    owners(0x570B, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        scene.cells[0].silent = true;
        let held: [OperationId; 4] =
            std::array::from_fn(|_| scene.submit(key(100), Request::Get, &[], 400_000));
        scene.round();
        assert!(
            (held.iter()).all(|id| scene.driver.admitted_us(*id).is_some()),
            "premise: endpoint 0's engine admitted four gets"
        );
        let waits = scene.submit(key(100), Request::Get, &[], 400_000);
        let other = scene.submit(key(101), Request::Get, &[], 400_000);
        let now = scene.now();
        scene.round();
        assert_eq!(
            [waits, other].map(|id| scene.driver.admitted_us(id)),
            [None, Some(now)],
            "the turn behind a get that endpoint 0 refuses for room and a get of endpoint 1's slot"
        );
        let ended = scene.end(other, 400);
        assert_eq!((ended.outcome, ended.endpoint), (Outcome::Missing, Some(1)));
    });
}

/// A signal shown to one endpoint's policy lifts the stop of another. Two slots list one endpoint each. Slot 0's owner serves and then takes no turn, and four gets of slot 0's key hold every request endpoint 0's engine admits; no owner stands at endpoint 1. A get of slot 0's key, a get of slot 1's key and a second get of slot 0's key are submitted in that order. The turn behind them has endpoint 0's engine refuse the first for receive room, which sets endpoint 0's stop. Endpoint 1's client refuses the second for no session, which its policy is shown, and the get ends `OwnerUnavailable` in that turn. The signal lifted every stop, so the third get is offered to endpoint 0's engine and refused for room as the first was: endpoint 0's client counts two refused offers in that one turn, and the driver counts both gets. A signal that lifted nothing leaves the third get unoffered, and each count reads one.
#[test]
fn a_signal_shown_to_one_endpoint_s_policy_lifts_the_stop_of_another() {
    owners_of(7, 0x570C, &two_slots(), 2, 1, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.until(400, "slot 0's owner serves", |scene| scene.serves(0));
        scene.cells[0].silent = true;
        let held: [OperationId; 4] =
            std::array::from_fn(|_| scene.submit(key(100), Request::Get, &[], 400_000));
        scene.round();
        assert!(
            (held.iter()).all(|id| scene.driver.admitted_us(*id).is_some()),
            "premise: endpoint 0's engine admitted four gets"
        );
        let refused = |scene: &Owners<'_>| {
            [
                scene.driver.client().refusals().receive_pressure,
                scene.driver.counters().refusals.receive_pressure,
            ]
        };
        let before = refused(&scene);
        let first = scene.submit(key(100), Request::Get, &[], 400_000);
        let dark = scene.submit(key(101), Request::Get, &[], 400_000);
        let third = scene.submit(key(100), Request::Get, &[], 400_000);
        let now = scene.now();
        scene.round();
        let Taken::Done(ended) = scene.driver.take(dark) else {
            panic!("the get of the dark slot has no terminal behind its turn");
        };
        assert_eq!(
            (ended.outcome, ended.decided_us),
            (Outcome::OwnerUnavailable, now),
            "premise: endpoint 1's client refused the get for no session, which its policy was shown"
        );
        assert_eq!(
            [first, third].map(|id| scene.driver.admitted_us(id)),
            [None, None],
            "premise: both gets of slot 0 wait"
        );
        let after = refused(&scene);
        assert_eq!(
            [after[0] - before[0], after[1] - before[1]],
            [2, 2],
            "endpoint 0's refused get calls and the driver's refused gets in the turn of the signal"
        );
    });
}

/// The owner leaves. Slot 0 lists the owner and a standby, slot 1 one endpoint, and the addresses of the standby and of slot 1's endpoint are dark, so three openings of each have failed and each waits the ceiling of four opening times for its next. In the turn of the standby's third failure the standby starts under a higher tenure and the former owner stops taking turns. A get admitted there ends by its wait of 2 ms with its first frame taken and no datagram since, which is silence: one floor past its admission the policy opens the former owner's session again, so its record leaves up. In that turn the standby's record, and no other, is hastened: its count of failed openings is zero and its next opening stands one opening time behind the turn, where slot 1's endpoint keeps its three failures and its time. The standby's READY then comes within twice the opening time of the former owner's leaving, and the slot's next put ends `Published` by the standby. `record` says whether the hastened record is read; the control reads the bound alone.
fn the_owner_leaves(record: bool) {
    owners(0x1EF7, &a_pair_and_one(), 3, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.until(400, "the owner serves", |scene| scene.serves(0));
        let stored = scene.put(key(100), 1, b"ahead of the leaving");
        assert_eq!(stored.outcome, Outcome::Published);
        scene.until(8_000, "the standby's third opening fails", |scene| {
            scene.driver.record_of(1).failed >= 3 && down(scene, 1).is_some()
        });
        let waits = down(&scene, 1).expect("the standby's record reads down");
        assert!(
            waits >= scene.now() + 3 * OPEN_US,
            "the standby's backoff stands below three opening times"
        );
        let elsewhere = scene.driver.record_of(2);
        assert_eq!(
            elsewhere,
            scene.driver.record_of(1),
            "the dark endpoints differ"
        );
        // The time a turn returns is the least over every endpoint: the owner at endpoint 0 is up with nothing pending, so the next work is the dark endpoints' next opening.
        assert_eq!(
            scene.round(),
            Some(waits),
            "the turn's next time left the dark endpoints' next opening out"
        );
        scene.launch(1, (SHARDS[0], 2, 0));
        scene.cells[0].silent = true;
        let short = scene.submit(key(100), Request::Get, &[], 2_000);
        assert_eq!(scene.end(short, 40).outcome, Outcome::Expired);
        scene.until(100, "the former owner's record leaves up", |scene| {
            !scene.driver.record_of(0).up()
        });
        let left_us = scene.now() - ROUND_US;
        if record {
            let hastened = scene.driver.record_of(1);
            let standing = Standing::Down {
                next_open_us: left_us + OPEN_US,
            };
            assert_eq!(
                (hastened.failed, hastened.standing),
                (0, standing),
                "the slot's other peer was not hastened"
            );
            assert_eq!(
                scene.driver.record_of(2),
                elsewhere,
                "a peer of another slot was hastened"
            );
            let opening = Standing::Opening { began_us: left_us };
            assert_eq!(scene.driver.record_of(0).standing, opening);
        }
        // The bound is held on a request: the standby's READY may come at any time, and the slot's next put is admitted within twice the opening time of the leaving.
        scene.until(4_000, "the standby's READY", |scene| scene.serves(1));
        let next = scene.put(key(102), 1, b"behind the leaving");
        assert_eq!((next.outcome, next.endpoint), (Outcome::Published, Some(1)));
        assert!(
            (next.admitted_us).is_some_and(|admitted| admitted <= left_us + 2 * OPEN_US),
            "the standby serves within twice the opening time of the owner's leaving"
        );
    });
}

#[test]
fn a_peer_that_leaves_up_hastens_its_slots_other_peers_and_the_slot_serves_within_the_bound() {
    the_owner_leaves(true);
}

/// The control: with no reset of the slot's other peers the standby keeps its backoff of four opening times, and its READY comes later than twice the opening time behind the former owner's leaving.
#[test]
#[should_panic(expected = "the standby serves within twice the opening time")]
fn negative_control_with_no_reset_of_the_slots_other_peers_the_standby_serves_late() {
    let _planted = plant(Plant::NoReset);
    the_owner_leaves(false);
}

/// The serving owner leaves a standby that reads up over a deposed session. Slot 0 lists endpoints 0 and 1. Endpoint 1's owner serves first, under the slot's first tenure, while no owner stands at endpoint 0. An owner then starts at endpoint 0 under a second, higher tenure and takes the slot: the slot's put is admitted at endpoint 0, which is listed first, so no request reaches endpoint 1, and endpoint 1's record still reads up over the session of the first tenure, which the route has left. Endpoint 1's owner is then replaced by one of a third tenure, and endpoint 0's owner stops taking turns. A get admitted at endpoint 0 ends in silence, and one floor past its admission endpoint 0's record leaves up. In that turn endpoint 1's record goes down as an unrouted refusal takes it, with its next opening one opening time behind the leaving. That opening's READY names the third tenure, and the slot's next put ends `Published` by endpoint 1, admitted within twice the opening time of the leaving. A reset that leaves every record that reads up as it stands shows endpoint 1 nothing: no session is opened with it, and the slot's requests go on to the silent owner.
#[test]
fn a_standby_that_reads_up_over_a_deposed_session_is_opened_within_one_opening_time_of_the_serving_owners_leaving()
 {
    owners(0x1EF8, &a_pair_and_one()[..1], 2, 3, |mut scene| {
        scene.launch(1, (SHARDS[0], 1, 0));
        scene.until(400, "the first owner serves", |scene| scene.serves(1));
        let first = scene.put(key(100), 1, b"under the first tenure");
        assert_eq!(
            (first.outcome, first.endpoint),
            (Outcome::Published, Some(1))
        );
        scene.launch(0, (SHARDS[0], 2, 0));
        scene.until(2_000, "the second owner's READY", |scene| scene.serves(0));
        let second = scene.put(key(102), 1, b"under the second tenure");
        assert_eq!(
            (second.outcome, second.endpoint),
            (Outcome::Published, Some(0))
        );
        scene.kill(1);
        scene.launch(1, (SHARDS[0], 3, 0));
        // The premise: no request reached endpoint 1 behind the takeover, and its record reads up over the session of the first tenure.
        let generation =
            |row: &PeerRow| (row.session.active).map(|active| active.tenure.generation.get());
        assert!(
            !scene.cells[1].keys.contains(&key(102)),
            "a request behind the takeover reached the deposed owner"
        );
        assert_eq!(
            (
                scene.driver.record_of(1).standing,
                generation(&scene.rows()[1])
            ),
            (Standing::Up { silence_us: None }, Some(1)),
            "the standby's record and the tenure of its session ahead of the leaving"
        );
        scene.cells[0].silent = true;
        let short = scene.submit(key(102), Request::Get, &[], 2_000);
        assert_eq!(scene.end(short, 40).outcome, Outcome::Expired);
        scene.until(100, "the serving owner's record leaves up", |scene| {
            !scene.driver.record_of(0).up()
        });
        let left_us = scene.now() - ROUND_US;
        let shown = scene.driver.record_of(1);
        let standing = Standing::Down {
            next_open_us: left_us + OPEN_US,
        };
        assert_eq!(
            (shown.failed, shown.standing),
            (0, standing),
            "the standby that read up over a deposed session was shown nothing at the serving owner's leaving"
        );
        let bound = 2 * OPEN_US / ROUND_US;
        scene.until(bound, "the standby's READY at the third tenure", |scene| {
            generation(&scene.rows()[1]) == Some(3)
        });
        let next = scene.put(key(104), 1, b"behind the leaving");
        assert_eq!((next.outcome, next.endpoint), (Outcome::Published, Some(1)));
        assert!(
            (next.admitted_us).is_some_and(|admitted| admitted <= left_us + 2 * OPEN_US),
            "the standby serves within twice the opening time of the serving owner's leaving"
        );
    });
}

/// The count of activating READYs `endpoint`'s client accepted, as the observer reads it.
fn readies(scene: &Owners<'_>, endpoint: usize) -> u64 {
    scene.rows()[endpoint].session.activations
}

/// The generation of the tenure that the READY of `endpoint`'s active session declared; `None` while no session is active.
fn tenure_of(scene: &Owners<'_>, endpoint: usize) -> Option<u64> {
    (scene.rows()[endpoint].session.active).map(|active| active.tenure.generation.get())
}

/// The generation of the tenure slot 0's route is bound to; `None` while it is bound to none.
fn bound(scene: &Owners<'_>) -> Option<u64> {
    match scene.routes.route(shard(SHARDS[0])) {
        Some(crate::failover::route::HighWater::Bound(tenure)) => Some(tenure.generation.get()),
        _ => None,
    }
}

/// The time at which the serving owner at `endpoint` leaves up, worked from the fixtures' clock: the owner stops taking turns, a get of `key` with a wait of 2 ms is admitted in the next round, at `a`, and ends `Expired` 20 rounds later with its first frame taken and no datagram since, which is silence; the policy opens the owner's session again one silence floor past the admission, 30 rounds, and the record leaves up in that turn. Returns that turn's time, `a + 3,000` microseconds, behind the round that took it.
fn the_serving_owner_leaves(scene: &mut Owners<'_>, endpoint: usize, key: [u8; 32]) -> u64 {
    scene.cells[endpoint].silent = true;
    let admitted_us = scene.now();
    let short = scene.submit(key, Request::Get, &[], 2_000);
    let ended = scene.end(short, 40);
    assert_eq!(
        (ended.outcome, ended.admitted_us, ended.decided_us),
        (Outcome::Expired, Some(admitted_us), admitted_us + 2_000),
        "the get the silent owner was sent"
    );
    scene.until(100, "the serving owner's record leaves up", |scene| {
        !scene.driver.record_of(endpoint).up()
    });
    let left_us = scene.now() - ROUND_US;
    assert_eq!(
        left_us,
        admitted_us + POLICY.silence_floor_us,
        "the serving owner's record left up at another time than one silence floor past the get's admission"
    );
    left_us
}

/// The serving owner leaves a standby that holds its slot's fault. Slot 0 lists endpoints 0 and 1, and slot 1 one endpoint that is dark throughout. Endpoint 0's owner serves under the slot's first tenure; endpoint 1's owner announced shard 11, so its record reads up and its row holds the slot's fault, and no request of the slot reaches it, since the walk stops at endpoint 0. A correct owner of the slot's shard at a second tenure then replaces endpoint 1's owner, and endpoint 0's owner stops taking turns. No request is submitted between the get that shows the silence and the correcting READY. In the turn endpoint 0's record leaves up, at `L`, endpoint 1's record goes down as an unrouted refusal takes it, its next opening one opening time behind, while its fault still stands; no session is opened with it before `L + 250` rounds; that opening's READY names the declared shard at the second tenure, which ends the fault and binds the route; no frame that carries a key stood on endpoint 1's link while it held the fault; and the slot's next put ends `Published` by endpoint 1 no later than `L + 500` rounds. Slot 1's dark endpoint is the sentinel: the case waits until its record reads down with three opening times left, and from there to the put's end its record and the HELLO frames on its link stand as they were. A showing that skips a slot-mate under the slot's fault leaves endpoint 1 up with no opening due: nothing opens a session with the correct owner, and the silent owner's session goes on admitting the slot's requests.
fn the_faulted_standby_behind_the_leaving() {
    owners(0x5E01, &a_pair_and_one(), 3, 3, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.until(400, "the owner serves", |scene| scene.serves(0));
        scene.launch(1, (11, 1, 0));
        scene.until(4_000, "the READY of another shard", |scene| {
            scene.rows()[1].fault == Some(shard(11))
        });
        let stored = scene.put(key(100), 1, b"under the first tenure");
        assert_eq!(
            (stored.outcome, stored.endpoint),
            (Outcome::Published, Some(0))
        );
        scene.kill(1);
        scene.launch(1, (SHARDS[0], 2, 0));
        scene.until(8_000, "the other slot's endpoint backs off", |scene| {
            down(scene, 2).is_some_and(|next| next >= scene.now() + 3 * OPEN_US)
        });
        let elsewhere = (scene.driver.record_of(2), scene.cells[2].hellos.clone());
        assert!(
            !elsewhere.1.is_empty(),
            "no HELLO toward the other slot's dark endpoint was decoded"
        );
        // The premise: the standby's record reads up under its slot's fault over the one session it ever held, and no request reached it.
        let seen = |scene: &Owners<'_>| {
            (
                scene.rows()[1].fault,
                readies(scene, 1),
                tenure_of(scene, 1),
            )
        };
        assert_eq!(
            (scene.driver.record_of(1).standing, seen(&scene)),
            (
                Standing::Up { silence_us: None },
                (Some(shard(11)), 1, Some(1))
            ),
            "the standby's record and its row ahead of the leaving"
        );
        let left_us = the_serving_owner_leaves(&mut scene, 0, key(100));
        let shown = scene.driver.record_of(1);
        let standing = Standing::Down {
            next_open_us: left_us + OPEN_US,
        };
        assert_eq!(
            (shown.failed, shown.standing, seen(&scene).0),
            (0, standing, Some(shard(11))),
            "the standby under its slot's fault was shown nothing at the serving owner's leaving"
        );
        // No request is submitted from here to the correcting READY: the policy's due tick alone opens the session.
        while scene.now() < left_us + OPEN_US {
            scene.round();
            assert_eq!(
                (scene.driver.record_of(1).standing, seen(&scene)),
                (standing, (Some(shard(11)), 1, Some(1))),
                "a session was opened with the standby ahead of its opening time, or its fault ended with no READY"
            );
        }
        let half = OPEN_US / 2 / ROUND_US;
        scene.until(half, "the READY of the correct owner", |scene| {
            readies(scene, 1) == 2
        });
        assert_eq!(
            (seen(&scene), bound(&scene)),
            ((None, 2, Some(2)), Some(2)),
            "the READY of the correct owner at the second tenure"
        );
        assert!(
            scene.cells[1].keys.is_empty(),
            "a request frame stood on the link of the endpoint under its slot's fault"
        );
        let next = scene.put(key(102), 1, b"behind the leaving");
        assert_eq!((next.outcome, next.endpoint), (Outcome::Published, Some(1)));
        assert!(
            next.decided_us <= left_us + 2 * OPEN_US,
            "the corrected standby served later than twice the opening time behind the serving owner's leaving"
        );
        assert!(
            !scene.cells[0].keys.contains(&key(102)),
            "a frame of the put behind the leaving reached the silent owner"
        );
        assert_eq!(
            (scene.driver.record_of(2), scene.cells[2].hellos.clone()),
            elsewhere,
            "the leaving or the showing reached an endpoint of another slot"
        );
    });
}

#[test]
fn a_standby_under_its_slots_fault_is_opened_within_one_opening_time_of_the_serving_owners_leaving()
{
    the_faulted_standby_behind_the_leaving();
}

/// The standby at endpoint 1 behind its READY at a deposed tenure in the round of time `answered_us`, which left its record at generation `generation`, while its slot recovers: the record reads down as an unrouted refusal takes it, its next opening one opening time behind that READY. The owner at endpoint 1 is then replaced by one of the slot's third tenure, ahead of that opening time, `launched` is called with it standing, and no request is submitted: the due tick opens the session, its READY is the endpoint's next activation and binds the route, and a put of `key` ends `Published` by endpoint 1 no later than twice the opening time behind `answered_us`.
fn the_standby_answered_low_and_is_replaced(
    scene: &mut Owners<'_>,
    answered_us: u64,
    generation: u64,
    key: [u8; 32],
    launched: impl FnOnce(&mut Owners<'_>),
) {
    let again = scene.driver.record_of(1);
    let standing = Standing::Down {
        next_open_us: answered_us + OPEN_US,
    };
    assert_eq!(
        (again.generation, again.failed, again.standing),
        (generation, 0, standing),
        "the standby that answered at a deposed tenure was shown nothing at its READY"
    );
    scene.kill(1);
    scene.launch(1, (SHARDS[0], 3, 0));
    launched(scene);
    assert!(
        scene.now() < answered_us + OPEN_US,
        "the third owner started behind the standby's next opening time"
    );
    let bound_rounds = 2 * OPEN_US / ROUND_US;
    scene.until(bound_rounds, "the third owner's READY", |scene| {
        readies(scene, 1) == generation + 1
    });
    assert_eq!(
        (
            scene.driver.session_generation(1),
            tenure_of(scene, 1),
            bound(scene)
        ),
        (generation + 1, Some(3), Some(3)),
        "the READY of the third tenure"
    );
    let next = scene.put(key, 1, b"behind the leaving");
    assert_eq!((next.outcome, next.endpoint), (Outcome::Published, Some(1)));
    assert!(
        next.decided_us <= answered_us + 2 * OPEN_US,
        "the third owner served later than twice the opening time behind the deposed owner's READY"
    );
}

/// The standby answers the one opening at a deposed tenure. Slot 0 lists endpoints 0 and 1. Endpoint 1's owner serves first, under the slot's first tenure; an owner then starts at endpoint 0 under a second tenure and takes the slot, and stops taking turns. Endpoint 1's first owner still stands. In the turn endpoint 0's record leaves up, at `L`, endpoint 1's record goes down for one opening time. Its deposed owner answers that opening at the first tenure: the READY, in the round of time `B`, is the endpoint's second activation and binds nothing, the route standing at the second tenure, and the record goes down again as an unrouted refusal takes it, its next opening at `B + 250` rounds. Endpoint 1's owner is replaced by one of a third tenure ahead of that time, and no request is submitted: the due tick opens the session, its READY is the third activation and binds the route, and the slot's next put ends `Published` by endpoint 1 no later than `B + 500` rounds, which is no later than `L + 1,000`. A showing made once, at the leaving alone, finds the record up again behind the deposed owner's READY with no opening due: nothing opens a session with the third owner.
fn the_deposed_standby_answers_behind_the_leaving() {
    owners(0x5E02, &a_pair_and_one()[..1], 2, 3, |mut scene| {
        scene.launch(1, (SHARDS[0], 1, 0));
        scene.until(400, "the first owner serves", |scene| scene.serves(1));
        let first = scene.put(key(100), 1, b"under the first tenure");
        assert_eq!(
            (first.outcome, first.endpoint),
            (Outcome::Published, Some(1))
        );
        scene.launch(0, (SHARDS[0], 2, 0));
        scene.until(2_000, "the second owner's READY", |scene| scene.serves(0));
        let second = scene.put(key(102), 1, b"under the second tenure");
        assert_eq!(
            (second.outcome, second.endpoint),
            (Outcome::Published, Some(0))
        );
        let seen = |scene: &Owners<'_>| (readies(scene, 1), tenure_of(scene, 1), bound(scene));
        assert_eq!(
            (scene.driver.record_of(1).standing, seen(&scene)),
            (Standing::Up { silence_us: None }, (1, Some(1), Some(2))),
            "the standby's record, its session and the route ahead of the leaving"
        );
        let left_us = the_serving_owner_leaves(&mut scene, 0, key(102));
        let shown = scene.driver.record_of(1);
        let standing = Standing::Down {
            next_open_us: left_us + OPEN_US,
        };
        assert_eq!(
            (shown.failed, shown.standing),
            (0, standing),
            "the standby that read up over a deposed session was shown nothing at the serving owner's leaving"
        );
        // The deposed owner answers the one opening: no request is submitted from here to the third owner's READY.
        let window = (OPEN_US + OPEN_US / 2) / ROUND_US;
        scene.until(window, "the deposed owner's READY", |scene| {
            readies(scene, 1) == 2
        });
        let answered_us = scene.now() - ROUND_US;
        assert!(
            (left_us + OPEN_US..=left_us + 2 * OPEN_US).contains(&answered_us),
            "the deposed owner's READY came ahead of the standby's opening time or later than one opening time behind it"
        );
        assert_eq!(
            seen(&scene),
            (2, Some(1), Some(2)),
            "the deposed owner's READY bound the route or named another tenure"
        );
        the_standby_answered_low_and_is_replaced(&mut scene, answered_us, 2, key(104), |_| ());
    });
}

#[test]
fn a_standby_that_answers_at_a_deposed_tenure_behind_the_leaving_is_opened_again_one_opening_time_later()
 {
    the_deposed_standby_answers_behind_the_leaving();
}

/// One slot of the endpoints `listed`, in that order, under the scenes' first shard.
fn one_slot(listed: &'static [u32]) -> [Slot<'static>; 1] {
    [Slot {
        shard: shard(SHARDS[0]),
        endpoints: listed,
    }]
}

/// An opening in flight at the loss. Slot 0 lists endpoints 0 and 1; endpoint 0's owner serves under the slot's second tenure and no owner stands at endpoint 1, whose openings fail. When an opening of endpoint 1 has just begun, at `b`, endpoint 0's owner stops taking turns. In the turn its record leaves up, endpoint 1's record keeps that opening and its start and loses its count of failed openings: no second opening starts beside it. An owner of the slot's first tenure then starts at endpoint 1 and answers a HELLO of that opening: its READY, at `B` inside one opening time of `b`, is the endpoint's first activation and binds nothing, and the record goes down as an unrouted refusal takes it, though no showing scheduled that opening. The owner is replaced at the third tenure and serves the slot's next put within twice the opening time of `B`, as [`the_standby_answered_low_and_is_replaced`] holds it. A classification of the openings alone that a showing scheduled leaves the record up behind that READY.
#[test]
fn a_ready_to_an_opening_in_flight_at_the_serving_owners_leaving_is_classified() {
    owners(0x5E03, &a_pair_and_one()[..1], 2, 3, |mut scene| {
        scene.launch(0, (SHARDS[0], 2, 0));
        scene.until(400, "the owner serves", |scene| scene.serves(0));
        let stored = scene.put(key(100), 1, b"under the second tenure");
        assert_eq!(
            (stored.outcome, stored.endpoint),
            (Outcome::Published, Some(0))
        );
        let opening = |scene: &Owners<'_>| match scene.driver.record_of(1).standing {
            Standing::Opening { began_us } => Some(began_us),
            Standing::Down { .. } | Standing::Up { .. } => None,
        };
        scene.until(
            8_000,
            "the standby's opening behind a failed one",
            |scene| scene.driver.record_of(1).failed >= 1 && opening(scene).is_some(),
        );
        let began_us = opening(&scene).expect("an opening in flight");
        the_serving_owner_leaves(&mut scene, 0, key(100));
        let kept = scene.driver.record_of(1);
        assert_eq!(
            (kept.failed, kept.standing),
            (0, Standing::Opening { began_us }),
            "the opening in flight at the leaving lost its start, or its record was not hastened"
        );
        scene.launch(1, (SHARDS[0], 1, 0));
        let rest = OPEN_US / ROUND_US;
        scene.until(rest, "the READY of the first tenure", |scene| {
            readies(scene, 1) == 1
        });
        let answered_us = scene.now() - ROUND_US;
        assert!(
            answered_us < began_us + OPEN_US,
            "the READY answered a later opening than the one in flight at the leaving"
        );
        assert_eq!(
            (tenure_of(&scene, 1), bound(&scene)),
            (Some(1), Some(2)),
            "the READY of the first tenure bound the route or named another tenure"
        );
        the_standby_answered_low_and_is_replaced(&mut scene, answered_us, 1, key(102), |_| ());
    });
}

/// Rounds with a get of key 100 submitted whenever none is pending, where `asked`, until `seen`, called behind each round, says true; at most `rounds`.
fn rounds_until(
    scene: &mut Owners<'_>,
    asked: bool,
    rounds: u64,
    what: &str,
    mut seen: impl FnMut(&Owners<'_>) -> bool,
) {
    let mut pending = None;
    for _ in 0..rounds {
        if asked && pending.is_none() {
            pending = Some(scene.submit(key(100), Request::Get, &[], 400_000));
        }
        scene.round();
        if pending.is_some_and(|id| !matches!(scene.driver.take(id), Taken::Pending)) {
            pending = None;
        }
        if seen(scene) {
            return;
        }
    }
    panic!("{what} within {rounds} rounds");
}

/// What a slot of three endpoints reads until its dark third endpoint counts its third failed opening from none, while gets of the slot follow one another where `asked`: the wait each failure of the third left, from the failure's turn to its next opening, and the time of each activating READY of `answering` meanwhile. The third's record is held equal ahead of and behind each turn that takes such a READY, so no READY of `answering` reaches it.
fn the_dark_thirds_waits(
    scene: &mut Owners<'_>,
    asked: bool,
    answering: usize,
) -> (Vec<u64>, Vec<u64>) {
    let (mut waits, mut answered) = (Vec::new(), Vec::new());
    let (mut third, mut count) = (scene.driver.record_of(2), readies(scene, answering));
    assert_eq!(
        third.failed, 0,
        "the dark endpoint's count of failed openings"
    );
    let what = "the dark endpoint's third failed opening";
    rounds_until(scene, asked, 12_000, what, |scene| {
        let now = scene.driver.record_of(2);
        if readies(scene, answering) > count {
            count += 1;
            answered.push(scene.now() - ROUND_US);
            assert_eq!(
                now, third,
                "an activating READY of endpoint {answering} changed the dark endpoint's record"
            );
        }
        if now.failed > third.failed {
            let next = down(scene, 2).expect("a failed opening leaves the record down");
            waits.push(next - (scene.now() - ROUND_US));
        }
        third = now;
        waits.len() == 3
    });
    (waits, answered)
}

/// A deposed first endpoint beside a serving second and a dark third. Slot 0 lists endpoints 0, 1 and 2. Endpoint 1's owner serves under the slot's second tenure; endpoint 0's owner answers under the first, having never held the route or, with `served`, having served a put before endpoint 1 took the slot; no owner stands at endpoint 2. Gets of the slot follow one another: each passes endpoint 0, which refuses it for no route, and is served by endpoint 1, so endpoint 0's record returns to up at each opening and leaves up at the next get, once an opening time. Those leavings reset nothing while endpoint 1 reads up and holds the route: endpoint 2's failed openings 1, 2 and 3 leave waits of 250, 500 and 1,000 rounds, the policy's backoff under the fixtures' opening time and its ceiling of four. Endpoint 0's READYs stand at least one opening time apart, and no get of the slot reaches it. A reset at each leaving of an endpoint that holds no fault zeros endpoint 2's count once an opening time, and each of its failures then leaves 250 rounds.
fn the_deposed_first_beside_a_serving_second(served: bool) {
    let seed = if served { 0x5E05 } else { 0x5E04 };
    owners(seed, &one_slot(&[0, 1, 2]), 3, 2, |mut scene| {
        if served {
            scene.launch(0, (SHARDS[0], 1, 0));
            scene.until(400, "the first endpoint serves", |scene| scene.serves(0));
            let stored = scene.put(key(102), 1, b"under the first tenure");
            assert_eq!(
                (stored.outcome, stored.endpoint),
                (Outcome::Published, Some(0))
            );
            scene.launch(1, (SHARDS[0], 2, 0));
        } else {
            scene.launch(1, (SHARDS[0], 2, 0));
            scene.until(400, "the second endpoint serves", |scene| scene.serves(1));
            scene.launch(0, (SHARDS[0], 1, 0));
        }
        scene.until(400, "both READYs", |scene| {
            readies(scene, 0) == 1 && readies(scene, 1) == 1
        });
        assert_eq!(
            (tenure_of(&scene, 0), bound(&scene)),
            (Some(1), Some(2)),
            "the first endpoint's tenure and the route ahead of the gets"
        );
        let (waits, answered) = the_dark_thirds_waits(&mut scene, true, 0);
        assert_eq!(
            waits,
            [OPEN_US, 2 * OPEN_US, 4 * OPEN_US],
            "the waits the dark endpoint's first three failed openings left"
        );
        assert!(
            answered.len() >= 3 && answered.windows(2).all(|pair| pair[1] - pair[0] >= OPEN_US),
            "the deposed endpoint's READYs meanwhile, at least three and one opening time apart: {answered:?}"
        );
        assert!(
            !scene.cells[0].keys.contains(&key(100)) && scene.cells[1].keys.contains(&key(100)),
            "a get of the slot reached the deposed endpoint, or none reached the serving one"
        );
        assert!(
            scene.driver.record_of(1).up() && readies(&scene, 1) == 1,
            "the serving endpoint's record left up, or a session was opened with it again"
        );
    });
}

#[test]
fn a_deposed_endpoints_leavings_leave_a_dark_mate_its_backoff_while_another_endpoint_serves() {
    the_deposed_first_beside_a_serving_second(false);
    the_deposed_first_beside_a_serving_second(true);
}

/// A deposed first endpoint beside a serving second and a third that reads up over a lower tenure. Slot 0 lists endpoints 0, 1 and 2: endpoint 1's owner serves under the slot's third tenure, and the owners at endpoints 0 and 2 answer under the first and the second, so neither holds the route and no get reaches endpoint 2, behind the endpoint that admits. Over four opening times of gets endpoint 0's record leaves up once an opening time and is opened again, four READYs in all, as the policy's backoff gives them. Endpoint 2's record stays up over its one session and no HELLO leaves toward it: a leaving while another endpoint of the slot reads up and holds the route shows no one anything. A showing at each leaving of an endpoint that holds no fault opens a session with endpoint 2 once an opening time.
#[test]
fn a_deposed_endpoints_leavings_open_no_session_with_an_up_mate_while_another_endpoint_serves() {
    owners(0x5E06, &one_slot(&[0, 1, 2]), 3, 3, |mut scene| {
        scene.launch(1, (SHARDS[0], 3, 0));
        scene.until(400, "the second endpoint serves", |scene| scene.serves(1));
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(2, (SHARDS[0], 2, 0));
        scene.until(400, "the READYs of the lower tenures", |scene| {
            readies(scene, 0) == 1 && readies(scene, 2) == 1
        });
        assert_eq!(
            (tenure_of(&scene, 2), bound(&scene)),
            (Some(2), Some(3)),
            "the third endpoint's tenure and the route ahead of the gets"
        );
        let hellos = scene.cells[2].hellos.clone();
        assert!(
            !hellos.is_empty(),
            "no HELLO toward the third endpoint was decoded"
        );
        let window = 4 * OPEN_US / ROUND_US;
        let mut rounds = 0;
        rounds_until(&mut scene, true, window, "the window", |scene| {
            rounds += 1;
            assert_eq!(
                (scene.driver.record_of(2).standing, readies(scene, 2)),
                (Standing::Up { silence_us: None }, 1),
                "a session was opened with the up mate while another endpoint of its slot served"
            );
            rounds == window
        });
        assert_eq!(
            readies(&scene, 0),
            4,
            "the deposed first endpoint's READYs in four opening times of gets"
        );
        assert_eq!(
            scene.cells[2].hellos, hellos,
            "a HELLO left toward the up mate"
        );
    });
}

/// A standby that answers every opening at a lower tenure inside a recovery, beside a dark mate. Slot 0 lists endpoints 0, 1 and 2: endpoint 0's owner serves under the slot's second tenure, endpoint 1's owner answers under the first and reads up, never offered a request, and no owner stands at endpoint 2, whose record reads down with three opening times left when endpoint 0's owner stops taking turns. In the turn endpoint 0's record leaves up, at `L`, endpoint 1 is shown an unrouted refusal and endpoint 2 is hastened: both read down with no failed opening and open at `L + 250` rounds. No request is submitted from there. Endpoint 1's owner answers each opening at its lower tenure and each READY is shown the refusal again, so its READYs follow one another at least one opening time apart with no offer between. Each such showing is the policy's decision for endpoint 1 alone: endpoint 2's record is equal ahead of and behind each of those turns, and behind the one hastening its failed openings 1, 2 and 3 leave waits of 250, 500 and 1,000 rounds. A showing that hastens the slot again at each unusable READY zeros endpoint 2's count once an opening time.
#[test]
fn a_standby_shown_at_each_unusable_ready_inside_a_recovery_resets_no_mate() {
    owners(0x5E07, &one_slot(&[0, 1, 2]), 3, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 2, 0));
        scene.until(400, "the first endpoint serves", |scene| scene.serves(0));
        scene.launch(1, (SHARDS[0], 1, 0));
        scene.until(400, "the READY of the lower tenure", |scene| {
            readies(scene, 1) == 1
        });
        let stored = scene.put(key(100), 1, b"under the second tenure");
        assert_eq!(
            (stored.outcome, stored.endpoint),
            (Outcome::Published, Some(0))
        );
        scene.until(8_000, "the dark endpoint backs off", |scene| {
            down(scene, 2).is_some_and(|next| next >= scene.now() + 3 * OPEN_US)
        });
        let left_us = the_serving_owner_leaves(&mut scene, 0, key(100));
        let due = Standing::Down {
            next_open_us: left_us + OPEN_US,
        };
        let records = [1, 2].map(|at| scene.driver.record_of(at));
        assert_eq!(
            records.map(|record| (record.failed, record.standing)),
            [(0, due), (0, due)],
            "the slot's other endpoints in the turn of the serving owner's leaving"
        );
        let (waits, answered) = the_dark_thirds_waits(&mut scene, false, 1);
        assert_eq!(
            waits,
            [OPEN_US, 2 * OPEN_US, 4 * OPEN_US],
            "the waits the dark endpoint's failed openings left behind the one hastening"
        );
        assert!(
            answered.len() >= 5 && answered.windows(2).all(|pair| pair[1] - pair[0] >= OPEN_US),
            "the standby's READYs with no request between, at least five and one opening time apart: {answered:?}"
        );
        assert_eq!(
            scene.cells[1].keys.len() + scene.cells[2].keys.len(),
            0,
            "a request frame left toward an endpoint that never held the route"
        );
    });
}

/// Ends the session endpoint 0's client holds as a spent send sequence ends it: the sequence is set to its last value and drawn once more. The client's state still reads `Active`, and its observer reads no active session.
fn spend_the_session_of_endpoint_0(scene: &mut Owners<'_>) {
    let sessions = scene.driver.client_mut().sessions_mut();
    sessions.set_send(PeerId(0), u64::MAX);
    assert!(
        sessions.next_sequence(PeerId(0)).is_err(),
        "a draw at the last send sequence ends the session"
    );
    let session = scene.rows()[0].session;
    assert_eq!(
        (session.state, session.active),
        (crate::net::client::SessionState::Active, None),
        "the observer of the spent session"
    );
    // The draw above is this fixture's own hold on the engine and no call of the driver's, so it sets no word: the scene keeps the rows anew.
    scene.rows = scene.rows();
}

/// The serving owner leaves a standby that reads up with no active session. Slot 0 lists endpoint 1 ahead of endpoint 0. Endpoint 0's owner serves first, under the slot's first tenure; endpoint 1's owner then takes the slot under the second, and the walk stops there, so endpoint 0's record still reads up. Endpoint 0's session is then ended as a spent send sequence ends it, so its record reads up over no session at all, and its owner is replaced by one of a third tenure. Endpoint 1's owner stops taking turns. In the turn its record leaves up, at `L`, endpoint 0's record goes down as an unrouted refusal takes it, its next opening at `L + 250` rounds; that opening's READY names the third tenure, and the slot's next put ends `Published` by endpoint 0 no later than `L + 500` rounds. A router that reads an endpoint with no active session as holding the route counts endpoint 0 as serving and begins nothing.
fn the_sessionless_standby_behind_the_leaving() {
    owners(0x5E08, &one_slot(&[1, 0]), 2, 3, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.until(400, "the first owner serves", |scene| scene.serves(0));
        let first = scene.put(key(100), 1, b"under the first tenure");
        assert_eq!(
            (first.outcome, first.endpoint),
            (Outcome::Published, Some(0))
        );
        scene.launch(1, (SHARDS[0], 2, 0));
        scene.until(2_000, "the second owner's READY", |scene| scene.serves(1));
        let second = scene.put(key(102), 1, b"under the second tenure");
        assert_eq!(
            (second.outcome, second.endpoint),
            (Outcome::Published, Some(1))
        );
        spend_the_session_of_endpoint_0(&mut scene);
        scene.kill(0);
        scene.launch(0, (SHARDS[0], 3, 0));
        assert_eq!(
            scene.driver.record_of(0).standing,
            Standing::Up { silence_us: None },
            "the standby's record ahead of the leaving"
        );
        let left_us = the_serving_owner_leaves(&mut scene, 1, key(102));
        let shown = scene.driver.record_of(0);
        let standing = Standing::Down {
            next_open_us: left_us + OPEN_US,
        };
        assert_eq!(
            (shown.failed, shown.standing),
            (0, standing),
            "the standby with no active session was shown nothing at the serving owner's leaving"
        );
        let window = (OPEN_US + OPEN_US / 2) / ROUND_US;
        scene.until(window, "the third owner's READY", |scene| {
            readies(scene, 0) == 2
        });
        assert_eq!(
            (tenure_of(&scene, 0), bound(&scene)),
            (Some(3), Some(3)),
            "the READY of the third tenure"
        );
        let next = scene.put(key(104), 1, b"behind the leaving");
        assert_eq!((next.outcome, next.endpoint), (Outcome::Published, Some(0)));
        assert!(
            next.decided_us <= left_us + 2 * OPEN_US,
            "the standby served later than twice the opening time behind the serving owner's leaving"
        );
    });
}

#[test]
fn a_standby_that_reads_up_with_no_active_session_is_opened_within_one_opening_time_of_the_serving_owners_leaving()
 {
    the_sessionless_standby_behind_the_leaving();
}

/// The latch is of the generation. Slot 0 lists endpoint 1 ahead of endpoint 0. Endpoint 1's owner serves first, under the slot's first tenure, so that generation of endpoint 1 held the route; endpoint 0's owner then takes the slot under the second. The slot's next put passes endpoint 1, which refuses it for no route, and endpoint 1's owner answers the opening behind that refusal at its first tenure again: endpoint 1's second generation reads up and never held the route. Endpoint 0's session is then ended as a spent send sequence ends it, so no endpoint of the slot reads up and holds the route. A put submitted for the round of time `s` is refused by endpoint 1 for no route and by endpoint 0 for no session, and ends `OwnerUnavailable` in that turn. Endpoint 1's leaving begins nothing, since its generation never held the route, so endpoint 0's refusal finds its record up and opens its session in that turn: the record reads an opening begun at `s`, and endpoint 1's reads down for one opening time. Endpoint 0's owner answers, and the slot's next put ends `Published` by it. A latch kept for the endpoint's lifetime qualifies endpoint 1's leaving: the recovery it begins shows endpoint 0 an unrouted refusal first, and endpoint 0's session is opened one opening time later, not in the turn of its refusal.
fn the_spent_holder_beside_a_deposed_first() {
    owners(0x5E09, &one_slot(&[1, 0]), 2, 2, |mut scene| {
        scene.launch(1, (SHARDS[0], 1, 0));
        scene.until(400, "the first owner serves", |scene| scene.serves(1));
        let first = scene.put(key(100), 1, b"under the first tenure");
        assert_eq!(
            (first.outcome, first.endpoint),
            (Outcome::Published, Some(1))
        );
        scene.launch(0, (SHARDS[0], 2, 0));
        scene.until(2_000, "the second owner's READY", |scene| scene.serves(0));
        let second = scene.put(key(102), 1, b"under the second tenure");
        assert_eq!(
            (second.outcome, second.endpoint),
            (Outcome::Published, Some(0))
        );
        let bound_rounds = 2 * OPEN_US / ROUND_US;
        scene.until(bound_rounds, "the deposed owner's second READY", |scene| {
            readies(scene, 1) == 2
        });
        assert_eq!(
            (
                scene.driver.record_of(1).standing,
                tenure_of(&scene, 1),
                bound(&scene)
            ),
            (Standing::Up { silence_us: None }, Some(1), Some(2)),
            "the deposed endpoint's second generation ahead of the put"
        );
        spend_the_session_of_endpoint_0(&mut scene);
        let asked_us = scene.now();
        let refused = scene.put(key(104), 1, b"behind the spent session");
        assert_eq!(
            (refused.outcome, refused.endpoint, refused.decided_us),
            (Outcome::OwnerUnavailable, None, asked_us),
            "the put both endpoints refused"
        );
        let standings = [0, 1].map(|at| scene.driver.record_of(at).standing);
        let expected = [
            Standing::Opening { began_us: asked_us },
            Standing::Down {
                next_open_us: asked_us + OPEN_US,
            },
        ];
        assert_eq!(
            standings, expected,
            "the holder whose session was spent was not opened in the turn of its refusal"
        );
        scene.until(OPEN_US / ROUND_US, "the holder's next READY", |scene| {
            readies(scene, 0) == 2
        });
        let next = scene.put(key(104), 1, b"behind the READY");
        assert_eq!((next.outcome, next.endpoint), (Outcome::Published, Some(0)));
    });
}

#[test]
fn a_holder_whose_session_is_spent_is_opened_in_the_turn_of_its_refusal_beside_a_deposed_mate() {
    the_spent_holder_beside_a_deposed_first();
}

/// The latch qualifies a serving endpoint that holds no route any more when its record leaves up. Slot 0 lists endpoints 0 and 1. Endpoint 1's owner serves first, under the slot's first tenure, and endpoint 0's owner takes the slot under the second, so endpoint 1's record reads up over a deposed session and endpoint 0's generation was seen holding the route. Endpoint 0's session is then ended as a spent send sequence ends it, and its owner stops taking turns: endpoint 0 holds no route when it leaves. A put submitted for the round of time `s` is refused by endpoint 0 for no session, which opens its session in that turn, so its record leaves up; by the latch that leaving begins the recovery, and endpoint 1 reads down for one opening time. Endpoint 1's deposed owner answers that opening at its first tenure, and since the slot recovers the record goes down again at that READY; the owner is then replaced at the third tenure and serves, as [`the_standby_answered_low_and_is_replaced`] holds it. A qualification by the route the leaver holds at its leaving alone begins nothing here: endpoint 1's READY then leaves its record up, and nothing opens a session with the third owner.
#[test]
fn a_serving_endpoint_whose_session_ended_begins_the_recovery_by_its_latch() {
    owners(0x5E0D, &a_pair_and_one()[..1], 2, 3, |mut scene| {
        scene.launch(1, (SHARDS[0], 1, 0));
        scene.until(400, "the first owner serves", |scene| scene.serves(1));
        scene.launch(0, (SHARDS[0], 2, 0));
        scene.until(2_000, "the second owner's READY", |scene| scene.serves(0));
        let second = scene.put(key(102), 1, b"under the second tenure");
        assert_eq!(
            (second.outcome, second.endpoint),
            (Outcome::Published, Some(0))
        );
        spend_the_session_of_endpoint_0(&mut scene);
        scene.cells[0].silent = true;
        let asked_us = scene.now();
        let refused = scene.put(key(104), 1, b"behind the spent session");
        assert_eq!(
            (refused.outcome, refused.endpoint, refused.decided_us),
            (Outcome::OwnerUnavailable, None, asked_us),
            "the put both endpoints refused"
        );
        let standings = [0, 1].map(|at| scene.driver.record_of(at).standing);
        let expected = [
            Standing::Opening { began_us: asked_us },
            Standing::Down {
                next_open_us: asked_us + OPEN_US,
            },
        ];
        assert_eq!(
            standings, expected,
            "the records in the turn of the spent holder's refusal"
        );
        let window = (OPEN_US + OPEN_US / 2) / ROUND_US;
        scene.until(window, "the deposed owner's READY", |scene| {
            readies(scene, 1) == 2
        });
        let answered_us = scene.now() - ROUND_US;
        assert_eq!(
            (tenure_of(&scene, 1), bound(&scene)),
            (Some(1), Some(2)),
            "the deposed owner's READY bound the route or named another tenure"
        );
        the_standby_answered_low_and_is_replaced(&mut scene, answered_us, 2, key(106), |_| ());
    });
}

/// A recovery classifies the READYs of its own slot alone. Slot 0 lists endpoints 0 and 1 and slot 1 endpoint 2. Endpoint 0's owner serves slot 0 and no owner stands at endpoint 1; endpoint 2's owner announced shard 11, so it holds slot 1's fault. Endpoint 0's owner stops taking turns and slot 0 begins standby recovery, which no endpoint ends. A get of slot 1 then passes endpoint 2 over, which takes its record down for one opening time; its owner answers that opening under shard 11 again and the record reads up. Over four opening times with no request of slot 1 no session is opened with endpoint 2: its READY was not classified, since its own slot recovers nothing. One flag for the whole router shows endpoint 2 an unrouted refusal at that READY and at each one after it.
#[test]
fn a_recovery_classifies_no_ready_of_another_slot() {
    owners(0x5E0E, &a_pair_and_one(), 3, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(2, (11, 1, 0));
        scene.until(4_000, "both READYs", |scene| {
            scene.serves(0) && scene.rows()[2].fault == Some(shard(11))
        });
        the_serving_owner_leaves(&mut scene, 0, key(100));
        let asked_us = scene.now();
        let passed = scene.submit(key(101), Request::Get, &[], 400_000);
        let passed = scene.end(passed, 1);
        assert_eq!(
            (passed.outcome, passed.endpoint),
            (Outcome::OwnerUnavailable, None)
        );
        assert_eq!(
            scene.driver.record_of(2).standing,
            Standing::Down {
                next_open_us: asked_us + OPEN_US
            },
            "the faulted endpoint of the other slot behind the get that passed it over"
        );
        let window = (OPEN_US + OPEN_US / 2) / ROUND_US;
        scene.until(window, "the faulted endpoint's next READY", |scene| {
            readies(scene, 2) == 2
        });
        let opened = |scene: &Owners<'_>| (readies(scene, 2), scene.cells[2].hellos.len());
        let before = opened(&scene);
        for _ in 0..IDLE {
            scene.round();
        }
        assert_eq!(
            (opened(&scene), scene.driver.record_of(2).up()),
            (before, true),
            "a session was opened with an endpoint of another slot while slot 0 recovered"
        );
        assert!(
            !scene.driver.record_of(0).up() && !scene.driver.record_of(1).up(),
            "slot 0's recovery ended with no endpoint that holds its route"
        );
    });
}

/// `rounds` rounds with no request, over which no session is opened with any endpoint: each endpoint's count of activating READYs and the HELLO frames on its link stand as they were.
fn idle(scene: &mut Owners<'_>, rounds: u64, what: &str) {
    let opened = |scene: &Owners<'_>| -> Vec<_> {
        (scene.cells.iter().enumerate())
            .map(|(at, cell)| (readies(scene, at), cell.hellos.len()))
            .collect()
    };
    let before = opened(scene);
    for _ in 0..rounds {
        scene.round();
    }
    assert_eq!(opened(scene), before, "{what}");
}

/// The window of every idle case: four opening times, 1,000 rounds.
const IDLE: u64 = 4 * OPEN_US / ROUND_US;

/// An idle client opens nothing behind a READY of another shard at a slot of one endpoint: the endpoint holds the slot's fault, its record reads up, and over four opening times with no request no session is opened with it.
#[test]
fn an_idle_client_opens_no_session_with_the_faulted_endpoint_of_a_slot_of_one() {
    owners(0x5E0A, &one_slot(&[0]), 1, 1, |mut scene| {
        scene.launch(0, (11, 1, 0));
        scene.until(400, "the READY of another shard", |scene| {
            scene.rows()[0].fault == Some(shard(11))
        });
        let what = "a session was opened with the faulted endpoint of a slot of one";
        idle(&mut scene, IDLE, what);
        assert!(scene.driver.record_of(0).up(), "{what}");
    });
}

/// A slot that never had a serving endpoint begins no recovery. Slot 0 lists endpoints 0 and 1, and its route stands above both owners' tenures from the start, as the READY of a successor that no slot lists raises it, so neither endpoint's READY ever binds it. Over four opening times with no request no session is opened. One put then passes both endpoints, each of which refuses it for no route: each record goes down for one opening time, as any refused endpoint's does, each owner answers the opening behind it at its own tenure, and both records read up again. Over four more opening times with no request no session is opened: the leaving of a generation that never held the route began no recovery, so no READY was classified. A leaving that qualifies under no fault alone begins one, and each endpoint is then opened once an opening time for as long as it answers.
fn the_slot_that_never_held_its_route() {
    owners(0x5E0B, &a_pair_and_one()[..1], 2, 2, |mut scene| {
        let above = crate::net::client::route::tests::tenure(9, 1, 0xEE);
        let raised = scene.routes.admit(shard(SHARDS[0]), above, || None);
        assert!(
            raised,
            "a response at a tenure binds a route that held none"
        );
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[0], 2, 0));
        let both = |scene: &Owners<'_>, count| [0, 1].iter().all(|&at| readies(scene, at) == count);
        scene.until(400, "both READYs", |scene| both(scene, 1));
        assert_eq!(bound(&scene), Some(9), "the route ahead of the requests");
        idle(
            &mut scene,
            IDLE,
            "a session was opened in a slot that never had a serving endpoint",
        );
        let asked_us = scene.now();
        let passed = scene.put(key(100), 1, b"unserved");
        assert_eq!(
            (passed.outcome, passed.endpoint, passed.decided_us),
            (Outcome::OwnerUnavailable, None, asked_us)
        );
        let due = Standing::Down {
            next_open_us: asked_us + OPEN_US,
        };
        assert_eq!(
            [0, 1].map(|at| scene.driver.record_of(at).standing),
            [due, due],
            "the records of the two endpoints that refused the put"
        );
        let window = (OPEN_US + OPEN_US / 2) / ROUND_US;
        scene.until(
            window,
            "each endpoint's READY behind its refusal",
            |scene| both(scene, 2),
        );
        idle(
            &mut scene,
            IDLE,
            "a session was opened behind the READYs of a slot whose refusals began no recovery",
        );
        assert!(
            scene.cells.iter().all(|cell| cell.keys.is_empty()),
            "a request frame left toward an endpoint that never held the route"
        );
    });
}

#[test]
fn a_slot_that_never_had_a_serving_endpoint_begins_no_recovery_and_opens_nothing_while_idle() {
    the_slot_that_never_held_its_route();
}

/// A recovery ends at the READY of an endpoint that holds the route. Slot 0 lists endpoints 0 and 1. Endpoint 0's owner serves under the slot's first tenure and stops taking turns, so the slot begins standby recovery; an owner of the second tenure then starts at endpoint 1, and its READY binds the route, which ends the recovery. The former owner then takes turns again and answers an opening of endpoint 0 at its first tenure: endpoint 0 reads up over a session that does not hold the route. Over four opening times with no request no session is opened with it, and its record stays up: the READY behind the recovery's end is not classified. A recovery that does not end at an up holder shows endpoint 0 an unrouted refusal at that READY and at each one after it, once an opening time.
fn the_recovery_ends_at_an_up_holder() {
    owners(0x5E0C, &a_pair_and_one()[..1], 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.until(400, "the owner serves", |scene| scene.serves(0));
        let stored = scene.put(key(100), 1, b"under the first tenure");
        assert_eq!(
            (stored.outcome, stored.endpoint),
            (Outcome::Published, Some(0))
        );
        the_serving_owner_leaves(&mut scene, 0, key(100));
        scene.launch(1, (SHARDS[0], 2, 0));
        let bound_rounds = 2 * OPEN_US / ROUND_US;
        scene.until(bound_rounds, "the standby's READY", |scene| scene.serves(1));
        assert_eq!(
            bound(&scene),
            Some(2),
            "the route behind the standby's READY"
        );
        scene.cells[0].silent = false;
        let count = readies(&scene, 0);
        scene.until(8 * bound_rounds, "the former owner's next READY", |scene| {
            readies(scene, 0) == count + 1
        });
        idle(
            &mut scene,
            IDLE,
            "a session was opened with the deposed mate behind the READY that ended the recovery",
        );
        assert_eq!(
            (scene.driver.record_of(0).standing, tenure_of(&scene, 0)),
            (Standing::Up { silence_us: None }, Some(1)),
            "the deposed mate's record and tenure behind the idle window"
        );
    });
}

#[test]
fn a_deposed_mates_ready_behind_the_end_of_a_recovery_opens_nothing_more_while_idle() {
    the_recovery_ends_at_an_up_holder();
}

/// The control: a showing at the recovery's beginning that skips an endpoint under its slot's fault leaves the faulted standby up with no opening due.
#[test]
#[should_panic(
    expected = "the standby under its slot's fault was shown nothing at the serving owner's leaving"
)]
fn negative_control_a_showing_that_skips_a_faulted_standby_leaves_it_up_at_the_leaving() {
    let _planted = plant(Plant::FaultedMateUnshown);
    the_faulted_standby_behind_the_leaving();
}

/// The control: a recovery that classifies no activating READY shows the standby once, at the leaving, and its deposed owner's READY leaves its record up.
#[test]
#[should_panic(
    expected = "the standby that answered at a deposed tenure was shown nothing at its READY"
)]
fn negative_control_a_recovery_that_classifies_no_ready_leaves_the_deposed_standby_up() {
    let _planted = plant(Plant::ActivationUnshown);
    the_deposed_standby_answers_behind_the_leaving();
}

/// The control: where every leaving under no fault qualifies, the refusals of a slot that never had a serving endpoint begin a recovery, and each endpoint is opened again behind its READY with no request.
#[test]
#[should_panic(
    expected = "a session was opened behind the READYs of a slot whose refusals began no recovery"
)]
fn negative_control_a_leaving_that_qualifies_without_the_route_begins_a_recovery() {
    let _planted = plant(Plant::EveryLeavingQualifies);
    the_slot_that_never_held_its_route();
}

/// The control: a latch kept for the endpoint's lifetime qualifies the leaving of a deposed endpoint's later generation, and the recovery it begins takes the spent holder's record down ahead of that holder's own refusal.
#[test]
#[should_panic(
    expected = "the holder whose session was spent was not opened in the turn of its refusal"
)]
fn negative_control_a_latch_of_the_endpoints_lifetime_qualifies_a_deposed_generations_leaving() {
    let _planted = plant(Plant::LatchKept);
    the_spent_holder_beside_a_deposed_first();
}

/// The control: a recovery that does not end at an up holder classifies the deposed mate's READY behind it, and that mate is opened once an opening time while no request arrives.
#[test]
#[should_panic(
    expected = "a session was opened with the deposed mate behind the READY that ended the recovery"
)]
fn negative_control_a_recovery_that_never_ends_goes_on_opening_a_deposed_mate() {
    let _planted = plant(Plant::RecoveryKept);
    the_recovery_ends_at_an_up_holder();
}

/// The control: a router that reads an endpoint with no active session as holding the route counts the sessionless standby as serving, so the serving owner's leaving begins nothing.
#[test]
#[should_panic(
    expected = "the standby with no active session was shown nothing at the serving owner's leaving"
)]
fn negative_control_an_endpoint_with_no_session_that_reads_as_holding_the_route_is_never_shown() {
    let _planted = plant(Plant::SessionlessHolds);
    the_sessionless_standby_behind_the_leaving();
}

/// The request fields under which `key` left toward `endpoint`'s owner: of its GET frames, and of its PUT BEGIN frames.
fn sent(scene: &Owners<'_>, endpoint: usize, key: [u8; 32]) -> (usize, usize) {
    let cell = &scene.cells[endpoint];
    (
        cell.gets.iter().filter(|get| get.0 == key).count(),
        cell.begins.iter().filter(|begin| begin.0 == key).count(),
    )
}

/// Fills the engine of endpoint 1, the last endpoint of a slot whose other endpoints are dark: endpoint 1's owner serves under the slot's first tenure and then stops taking turns, and four gets of key 100 are admitted there, which is every request the engine holds.
fn the_later_endpoint_holds_no_room(scene: &mut Owners<'_>) {
    scene.launch(1, (SHARDS[0], 1, 0));
    scene.until(400, "the later endpoint serves", |scene| scene.serves(1));
    scene.cells[1].silent = true;
    let held: [OperationId; 4] =
        std::array::from_fn(|_| scene.submit(key(100), Request::Get, &[], 400_000));
    scene.round();
    assert!(
        (held.iter()).all(|id| scene.driver.admitted_us(*id).is_some()),
        "the later endpoint's engine admitted fewer than four gets"
    );
}

/// A request that waits for the engine's room at a later endpoint revisits the earlier endpoint that took its slot. Slot 0 lists endpoints 0 and 1; no owner stands at endpoint 0, and endpoint 1's engine holds no room, as [`the_later_endpoint_holds_no_room`] leaves it. A fifth request, a get of another key or with `put` a put of it, passes endpoint 0, which refuses it for no session, and waits at endpoint 1: no engine admitted it and no frame of its key left on either link. An owner of the second tenure then starts at endpoint 0. In the turn its READY raises the route, endpoint 1's client refuses the waiting request for no route; the request is offered once to endpoint 0, which now holds the route, and is admitted there in that turn. The get ends `Missing` by endpoint 0, the put `Published` by it, under one request field on endpoint 0's link and none on endpoint 1's. A place that only rises ends the request `OwnerUnavailable` by no endpoint behind endpoint 1's refusal, though no engine ever admitted it. The get runs over a slot that lists a third endpoint first, dark throughout, so the read of the passed prefix passes an endpoint that does not hold the route: a revisit of the slot's first endpoint, whatever it holds, ends that get `OwnerUnavailable` too.
fn the_waiting_request_revisits(put: bool) {
    let (seed, listed, endpoints): (u64, &'static [u32], usize) = if put {
        (0x6E02, &[0, 1], 2)
    } else {
        (0x6E01, &[2, 0, 1], 3)
    };
    owners(seed, &one_slot(listed), endpoints, 2, |mut scene| {
        the_later_endpoint_holds_no_room(&mut scene);
        let (asked, bytes): (Request, &[u8]) = if put {
            (put_of(1, b"waited"), b"waited")
        } else {
            (Request::Get, &[])
        };
        let waiting = scene.submit(key(104), asked, bytes, 400_000);
        scene.round();
        scene.round();
        assert!(
            matches!(scene.driver.take(waiting), Taken::Pending)
                && scene.driver.admitted_us(waiting).is_none(),
            "the fifth request does not wait for the later endpoint's room"
        );
        assert_eq!(
            [sent(&scene, 0, key(104)), sent(&scene, 1, key(104))],
            [(0, 0), (0, 0)],
            "a frame of the waiting request left"
        );
        scene.launch(0, (SHARDS[0], 2, 0));
        scene.until(2_000, "the earlier endpoint's READY", |scene| {
            scene.serves(0)
        });
        let taken_us = scene.now() - ROUND_US;
        let ended = scene.end(waiting, 400);
        let (outcome, fields) = if put {
            (Outcome::Published, (0, 1))
        } else {
            (Outcome::Missing, (1, 0))
        };
        assert_eq!(
            (ended.outcome, ended.endpoint, ended.admitted_us),
            (outcome, Some(0), Some(taken_us)),
            "the request that waited at the later endpoint, and the turn that admitted it"
        );
        assert_eq!(
            [sent(&scene, 0, key(104)), sent(&scene, 1, key(104))],
            [fields, (0, 0)],
            "the request fields of the waiting request on each link"
        );
        assert!(
            scene.cells.iter().skip(2).all(|cell| cell.keys.is_empty()),
            "a request frame left toward the endpoint that stayed dark"
        );
    });
}

#[test]
fn a_get_that_waits_at_a_later_endpoint_is_admitted_at_the_earlier_one_that_took_its_slot() {
    the_waiting_request_revisits(false);
}

#[test]
fn a_put_that_waits_at_a_later_endpoint_is_begun_once_at_the_earlier_one_that_took_its_slot() {
    the_waiting_request_revisits(true);
}

/// A revisit that finds no room keeps the request at the earlier endpoint. The table holds ten operations. Slot 0 lists endpoints 0 and 1, endpoint 0 is dark and endpoint 1's engine holds no room, as [`the_later_endpoint_holds_no_room`] leaves it. Five more gets, the last of a key of its own, wait at endpoint 1. An owner of the second tenure starts at endpoint 0, and in the turn its READY raises the route each of the five is refused by endpoint 1's client for no route, once, and offered to endpoint 0: the first four are admitted, which is every request endpoint 0's engine holds, and the fifth finds no room. It waits at endpoint 0, with no admission and no frame of its key on either link, and is admitted there once room returns: it ends `Missing` by endpoint 0 under one request field, and endpoint 1's own client counts five refused offers for no route over the whole history, one for each get and none for the turns the fifth waited, beside the driver's count of the five gets. A revisit that leaves the request at the later endpoint has endpoint 1's client refuse it again in each of those turns, which the driver's count, a get once a cause, does not show.
#[test]
fn a_revisit_that_finds_no_room_waits_at_the_earlier_endpoint_and_is_admitted_there() {
    owners_of(10, 0x6E03, &a_pair_and_one()[..1], 2, 2, |mut scene| {
        the_later_endpoint_holds_no_room(&mut scene);
        let waiting: [OperationId; 5] = std::array::from_fn(|at| {
            let first = if at < 4 { 102 } else { 104 };
            scene.submit(key(first), Request::Get, &[], 400_000)
        });
        scene.round();
        // The driver's count holds a get once for a cause, so the refusals of one get at one endpoint are read from that endpoint's own client.
        let refusals = |scene: &Owners<'_>| {
            [
                scene.driver.client_of(1).refusals().unrouted,
                scene.driver.counters().refusals.unrouted,
            ]
        };
        let refused = refusals(&scene);
        scene.launch(0, (SHARDS[0], 2, 0));
        scene.until(2_000, "the earlier endpoint's READY", |scene| {
            scene.serves(0)
        });
        let taken_us = scene.now() - ROUND_US;
        let admitted = waiting.map(|id| scene.driver.admitted_us(id));
        assert_eq!(
            admitted,
            [
                Some(taken_us),
                Some(taken_us),
                Some(taken_us),
                Some(taken_us),
                None
            ],
            "the turn that admitted each get that waited at the later endpoint"
        );
        assert_eq!(
            [sent(&scene, 0, key(104)), sent(&scene, 1, key(104))],
            [(0, 0), (0, 0)],
            "a frame of the get that found no room left"
        );
        let ended = scene.end(waiting[4], 400);
        assert_eq!(
            (ended.outcome, ended.endpoint),
            (Outcome::Missing, Some(0)),
            "the get that waited for the earlier endpoint's room"
        );
        assert!(
            ended
                .admitted_us
                .is_some_and(|admitted| admitted > taken_us),
            "the get that found no room was admitted in the turn of its revisit"
        );
        assert_eq!(
            [sent(&scene, 0, key(104)), sent(&scene, 1, key(104))],
            [(1, 0), (0, 0)],
            "the request fields of the get that found no room"
        );
        let behind = refusals(&scene);
        assert_eq!(
            [behind[0] - refused[0], behind[1] - refused[1]],
            [5, 5],
            "endpoint 1's refused offers for no route behind the takeover, and the driver's refused gets"
        );
    });
}

/// An invalidate that waits at a later endpoint is never moved back. Slot 0 lists endpoints 0 and 1; no owner stands at endpoint 0, and endpoint 1's owner serves under the slot's first tenure. The link toward endpoint 1's owner then refuses every send, so an invalidate submitted there passes endpoint 0, which refuses it for no session, and waits at endpoint 1, unsent: the engine reports the refused frame as no room. An owner of the second tenure starts at endpoint 0. In the turn its READY raises the route, endpoint 1's client refuses the invalidate for no route, and it ends `OwnerUnavailable` by no endpoint in that turn, with no INVALIDATE of its key toward either owner. A revisit that took an invalidate too would send it to endpoint 0, whose owner acknowledges it.
#[test]
fn an_invalidate_that_waits_at_a_later_endpoint_is_not_moved_to_the_earlier_one_that_took_its_slot()
{
    owners(0x6E04, &a_pair_and_one()[..1], 2, 2, |mut scene| {
        scene.launch(1, (SHARDS[0], 1, 0));
        scene.until(400, "the later endpoint serves", |scene| scene.serves(1));
        let blocked = crate::net::link::Faults {
            would_block: 100,
            ..Default::default()
        };
        scene.cells[1].net.borrow_mut().set_faults(1, blocked);
        let asked = Request::Invalidate { low: 1, high: 1 };
        let waiting = scene.submit(key(100), asked, &[], 400_000);
        scene.round();
        scene.round();
        assert!(
            matches!(scene.driver.take(waiting), Taken::Pending)
                && scene.driver.admitted_us(waiting).is_none(),
            "the invalidate does not wait unsent at the later endpoint"
        );
        scene.launch(0, (SHARDS[0], 2, 0));
        scene.until(2_000, "the earlier endpoint's READY", |scene| {
            scene.serves(0)
        });
        let taken_us = scene.now() - ROUND_US;
        let Taken::Done(ended) = scene.driver.take(waiting) else {
            panic!("the invalidate outlived the turn that took the earlier endpoint's READY");
        };
        assert_eq!(
            (ended.outcome, ended.endpoint, ended.decided_us),
            (Outcome::OwnerUnavailable, None, taken_us),
            "the invalidate that waited at the later endpoint"
        );
        for _ in 0..8 {
            scene.round();
        }
        assert_eq!(
            scene.cells[0].invalidates.len() + scene.cells[1].invalidates.len(),
            0,
            "an INVALIDATE of the waiting invalidate left toward an owner"
        );
    });
}

/// [`Record::hastened`](crate::net::driver::Record::hastened) over each standing, at 1,000,000 microseconds under the fixtures' opening time of 25,000: a record that reads down far ahead opens one opening time behind the reset, one that would open sooner keeps its time, and both lose their count of failed openings; an opening in flight and a record that reads up keep their standing; the generation stands; and a reset at the last microsecond opens there.
#[test]
fn a_hastened_record_opens_within_one_opening_time_and_keeps_an_opening_and_a_session() {
    use crate::net::driver::{Bounds, Record};
    let bounds = Bounds::new(POLICY, &client_config(0)).expect("the fixtures' policy");
    let (now, far) = (1_000_000, 9_000_000);
    let record = |failed, standing| Record {
        generation: 7,
        failed,
        standing,
    };
    let down = |next_open_us| Standing::Down { next_open_us };
    let opening = Standing::Opening { began_us: 990_000 };
    let up = Standing::Up {
        silence_us: Some(far),
    };
    let rows = [
        (record(3, down(far)), now, record(0, down(now + OPEN_US))),
        (record(3, down(now + 1)), now, record(0, down(now + 1))),
        (record(3, down(0)), now, record(0, down(0))),
        (record(2, opening), now, record(0, opening)),
        (record(0, up), now, record(0, up)),
        (
            record(1, down(u64::MAX)),
            u64::MAX,
            record(0, down(u64::MAX)),
        ),
    ];
    for (before, at, after) in rows {
        assert_eq!(before.hastened(&bounds, at), after, "{before:?} at {at}");
    }
}

/// An endpoint that stands in the wrong slot. Slot 0 declares shard 7 and lists endpoints 0 and 1, slot 1 declares shard 9 and lists endpoint 2. The owner at endpoint 0 announces shard 11, which no slot declares; the owners at endpoints 1 and 2 announce their slots' shards. Endpoint 0's row holds its slot's fault, the shard its READY named, and reads not admitted, beside an active session; the other two rows read admitted with no fault. Slot 0's put is offered to endpoint 0 in no frame and ends `Published` by endpoint 1, and slot 1's put by endpoint 2: the undeclared shard takes no place and no route of the table, which counts the two places that the build held of its five and refuses no frame, and every declared shard has its own. A client that hands the routes the READY of any shard gives the undeclared shard a third place.
#[test]
fn an_endpoint_whose_ready_names_another_shard_holds_its_slots_fault_and_every_declared_slot_serves()
 {
    owners(0x5107, &a_pair_and_one(), 3, 3, |mut scene| {
        scene.launch(0, (11, 1, 0));
        scene.launch(1, (SHARDS[0], 1, 0));
        scene.launch(2, (SHARDS[1], 1, 0));
        scene.until(4_000, "every owner's READY", |scene| {
            (scene.rows().iter()).all(|row| row.session.active.is_some())
        });
        let rows = scene.rows();
        let read = |row: &PeerRow| (row.slot, row.admitted, row.fault);
        assert_eq!(read(&rows[0]), (0, false, Some(shard(11))));
        assert_eq!(read(&rows[1]), (0, true, None));
        assert_eq!(read(&rows[2]), (1, true, None));
        for (first, endpoint) in [(100, 1), (101, 2)] {
            let ended = scene.put(key(first), 1, b"declared");
            assert_eq!(
                (ended.outcome, ended.endpoint),
                (Outcome::Published, Some(endpoint)),
                "the put of key {first}"
            );
        }
        assert!(
            scene.cells[0].keys.is_empty(),
            "the endpoint under its slot's fault was sent a request"
        );
        let table = (scene.routes.held(), scene.routes.capacity());
        assert_eq!(table, (2, 5), "routes held, of the table's");
        assert_eq!(scene.routes.route(shard(11)), None);
        assert_eq!(scene.routes.refused(), 0);
    });
}

/// An endpoint list under another slot's number. Slot 0 declares shard 7 and lists endpoints 0 and 1, slot 1 declares shard 9 and lists endpoint 2. The owner at endpoint 0 announces shard 9, which slot 1 declares and slot 0 does not: endpoint 0 holds slot 0's fault, named by the shard it announced, and serves neither slot. While slot 1's own endpoint is dark, a put of slot 1's key ends `OwnerUnavailable` by no endpoint, though endpoint 0 holds a session of that very shard, and a put of slot 0's key is served by endpoint 1. Then slot 1's owner starts at a higher tenure and serves its slot. No request frame reaches endpoint 0.
#[test]
fn an_endpoint_that_announces_another_slots_declared_shard_holds_its_own_slots_fault_and_serves_neither()
 {
    owners(0x5109, &a_pair_and_one(), 3, 3, |mut scene| {
        scene.launch(0, (SHARDS[1], 1, 0));
        scene.launch(1, (SHARDS[0], 1, 0));
        scene.until(4_000, "the READYs of slot 0's endpoints", |scene| {
            (scene.rows()[..2].iter()).all(|row| row.session.active.is_some())
        });
        let read = |row: &PeerRow| (row.slot, row.admitted, row.fault);
        let rows = scene.rows();
        assert_eq!(read(&rows[0]), (0, false, Some(shard(SHARDS[1]))));
        assert_eq!(read(&rows[1]), (0, true, None));
        let dark = scene.put(key(101), 1, b"slot 1, dark");
        assert_eq!(
            (dark.outcome, dark.endpoint),
            (Outcome::OwnerUnavailable, None)
        );
        let own = scene.put(key(100), 1, b"slot 0");
        assert_eq!((own.outcome, own.endpoint), (Outcome::Published, Some(1)));
        assert!(
            down(&scene, 0).is_some(),
            "the put that passed the faulted endpoint over showed its policy nothing"
        );
        scene.launch(2, (SHARDS[1], 2, 0));
        scene.until(4_000, "slot 1's owner serves", |scene| scene.serves(2));
        let served = scene.put(key(101), 1, b"slot 1");
        assert_eq!(
            (served.outcome, served.endpoint),
            (Outcome::Published, Some(2))
        );
        assert!(
            scene.cells[0].keys.is_empty(),
            "the endpoint under its slot's fault was sent a request"
        );
    });
}

/// The tenure that an owner launched at `endpoint` under `tenured` names in its READY, from the launch's own values: the generation as given, the epoch of the session behind the acknowledged bump of `attempts`, which is twice `attempts + 1`, and the host of the endpoint's attachment.
fn named(endpoint: usize, tenured: Tenured) -> Tenure {
    let (_, generation, attempts) = tenured;
    Tenure {
        generation: ShardGeneration::new(generation).expect("a generation above zero"),
        epoch: ActivatedEpoch::new(2 * (attempts + 1)).expect("an even epoch"),
        host: attachment(endpoint, tenured).exhid,
    }
}

/// The owner that slot 1 of [`two_slots`] declares, at endpoint 1: shard 9 at generation 1 behind no earlier attempt.
const DECLARED: Tenured = (SHARDS[1], 1, 0);

/// Holds that slot 1's declared owner serves at endpoint 1 under the tenure its launch named: the route of shard 9 is bound to that tenure, and a put of slot 1's key, a get of its bytes and an invalidate of its version each end by endpoint 1.
fn the_declared_owner_serves(scene: &mut Owners<'_>, what: &str) {
    let owner = named(1, DECLARED);
    let row = scene.rows()[1];
    assert_eq!(
        (
            row.admitted,
            row.fault,
            row.session.active.map(|active| active.tenure)
        ),
        (true, None, Some(owner)),
        "{what}: the premise, the declared owner's READY names the launch's tenure"
    );
    assert_eq!(
        scene.routes.route(shard(SHARDS[1])),
        Some(HighWater::Bound(owner)),
        "{what}: the route of the shard that slot 1 declares"
    );
    let ended = serve(scene, key(101), b"declared");
    let read = ended
        .each_ref()
        .map(|ended| (ended.outcome, ended.endpoint));
    let expected = [Outcome::Published, Outcome::Complete, Outcome::Acknowledged];
    assert_eq!(
        read,
        expected.map(|outcome| (outcome, Some(1))),
        "{what}: the put, the get and the invalidate of slot 1's key"
    );
    assert_eq!(ended[1].bytes(), b"declared", "{what}: the get's bytes");
}

/// A slot's route is raised by its own endpoints' READYs alone. Slot 0 declares shard 7 and lists endpoint 0; slot 1 declares shard 9 and lists endpoint 1, whose owner serves at generation 1 behind no earlier attempt. The owner at endpoint 0 announces shard 9 under a host of its own, at the declared owner's `(g, a)` or one attempt above it, ahead of the declared owner's READY or behind it. In each of the four, endpoint 0 holds slot 0's fault under the shard it announced and is sent no request, the route of shard 9 is bound to the declared owner's tenure, and slot 1's put, get and invalidate end by endpoint 1. A client that hands the routes the READY of any shard leaves that route a Conflict at the equal `(g, a)` and bound to endpoint 0's host above it, and slot 1's put ends `OwnerUnavailable`.
#[test]
fn a_ready_of_another_slots_shard_at_or_above_its_owners_tenure_leaves_that_owner_the_route() {
    let orders = [(0, true), (0, false), (1, true), (1, false)];
    for (case, (attempts, ahead)) in orders.into_iter().enumerate() {
        let what = format!(
            "one attempt {} the owner's, {} its READY",
            if attempts == 0 { "level with" } else { "above" },
            if ahead { "ahead of" } else { "behind" }
        );
        owners(0x8206 + case as u64, &two_slots(), 2, 2, |mut scene| {
            let announced = (SHARDS[1], 1, attempts);
            let launches = if ahead {
                [(0, announced), (1, DECLARED)]
            } else {
                [(1, DECLARED), (0, announced)]
            };
            for (endpoint, tenured) in launches {
                scene.launch(endpoint, tenured);
                scene.until(4_000, "the launched owner's READY", |scene| {
                    scene.rows()[endpoint].session.active.is_some()
                });
            }
            let row = scene.rows()[0];
            assert_eq!(
                (row.slot, row.admitted, row.fault),
                (0, false, Some(shard(SHARDS[1]))),
                "{what}: the row of the endpoint that announced slot 1's shard"
            );
            assert_eq!(
                row.session.active.map(|active| active.tenure),
                Some(named(0, announced)),
                "{what}: the premise, endpoint 0's READY names the launch's tenure"
            );
            the_declared_owner_serves(&mut scene, &what);
            assert!(
                scene.cells[0].keys.is_empty(),
                "{what}: the endpoint under its slot's fault was sent a request"
            );
        });
    }
}

/// The control beside the case above: an endpoint that announces its own slot's shard raises that shard's route. One slot declares shard 9 and lists endpoints 0 and 1. Endpoint 1's owner serves at generation 1 behind no earlier attempt, and the owner at endpoint 0 then announces shard 9 one attempt above it: endpoint 0 is admitted with no fault, the route of shard 9 is bound to endpoint 0's tenure, and the slot's next put is `Published` by endpoint 0. A client that turns down the READY of its own slot's shard leaves the route at endpoint 1's tenure.
#[test]
fn a_ready_of_the_endpoints_own_slots_shard_above_the_serving_tenure_raises_the_route() {
    let slot = [Slot {
        shard: shard(SHARDS[1]),
        endpoints: &[0, 1],
    }];
    owners(0x8216, &slot, 2, 2, |mut scene| {
        scene.launch(1, DECLARED);
        scene.until(4_000, "endpoint 1's owner serves", |scene| scene.serves(1));
        let above = (SHARDS[1], 1, 1);
        scene.launch(0, above);
        scene.until(4_000, "endpoint 0's READY", |scene| {
            scene.rows()[0].session.active.is_some()
        });
        let row = scene.rows()[0];
        assert_eq!((row.slot, row.admitted, row.fault), (0, true, None));
        assert_eq!(
            scene.routes.route(shard(SHARDS[1])),
            Some(HighWater::Bound(named(0, above))),
            "the route of the slot's shard behind a READY of its own endpoint at a higher tenure"
        );
        let put = scene.put(key(100), 1, b"raised");
        assert_eq!((put.outcome, put.endpoint), (Outcome::Published, Some(0)));
    });
}

/// A session of endpoint 0 as a frame's header names it: its owner's boot nonce, its client's boot nonce and its epoch.
type Session = ([u8; 16], [u8; 16], u64);

/// Queues toward the driver, on endpoint 0's link, an INVALIDATED that the owner's key seals under `session` at a sequence that session has not seen, takes one round, and returns how many frames that round's polls counted as unrouted and how many late results it brought. A session that admits the frame hands it to the driver, which holds no invalidate of it and counts one late result; a session the routes do not admit drops it and counts it unrouted.
fn an_unasked_response_at_endpoint_0(scene: &mut Owners<'_>, session: Session) -> (u64, u64) {
    let frame = sealed_invalidated(session, 1 << 20, (1, key(101), 1, 1));
    let before = (
        scene.driver.unrouted(),
        scene.driver.counters().late_results,
    );
    scene.cells[0].net.borrow_mut().inject(0, &frame);
    scene.round();
    (
        scene.driver.unrouted() - before.0,
        scene.driver.counters().late_results - before.1,
    )
}

/// A response under a session of another slot's shard raises no route, also in the receive that brings the session's READY. Slot 1's declared owner serves shard 9 at endpoint 1, and the owner at endpoint 0 of slot 0 then announces shard 9 one attempt above it. While that READY stands on the link, unread, an INVALIDATED of its session, which no request asked for, is queued behind it, so one receive brings both: the client takes the READY, drops the response and counts it unrouted, the driver counts no late result, the route of shard 9 stays bound to the declared owner's tenure, and slot 1 serves. A client that turns down the READY and the ownership frame of another shard and withholds no session asks the routes for that response, which binds the route to endpoint 0's higher tenure, and takes the frame; the poll's route check withholds such a session only behind the receive.
#[test]
fn a_response_under_a_session_of_another_slots_shard_is_dropped_and_raises_no_route() {
    owners(0x8226, &two_slots(), 2, 2, |mut scene| {
        scene.launch(1, DECLARED);
        scene.until(4_000, "slot 1's owner serves", |scene| scene.serves(1));
        let above = (SHARDS[1], 1, 1);
        scene.launch(0, above);
        // The READY that stands on endpoint 0's link toward the driver, which no poll has taken yet.
        let standing = |scene: &Owners<'_>| {
            let mut ready = None;
            scene.cells[0].net.borrow_mut().retain(0, |bytes| {
                let header = Message::decode(0, 0, 0, bytes).header;
                ready = header.filter(|header| header.kind == Kind::Ready).or(ready);
                true
            });
            ready
        };
        let ready = (0..4_000).find_map(|_| {
            scene.round();
            standing(&scene)
        });
        let ready =
            ready.expect("the premise: endpoint 0's owner answers the opening with a READY");
        assert_eq!(
            scene.rows()[0].session.active,
            None,
            "the premise: the READY is not yet read"
        );
        let session = (ready.owner_nonce, ready.client_nonce, ready.epoch);
        let counted = an_unasked_response_at_endpoint_0(&mut scene, session);
        let active = scene.rows()[0].session.active.expect("an active session");
        assert_eq!(
            (active.shard, active.tenure),
            (shard(SHARDS[1]), named(0, above)),
            "the premise: the round took the READY of slot 1's shard, above its owner's tenure"
        );
        the_declared_owner_serves(&mut scene, "behind a response of endpoint 0's session");
        assert_eq!(
            counted,
            (1, 0),
            "the unrouted frames and the late results of the round that took the response"
        );
    });
}

/// A session whose READY named another slot's shard stays withheld where the table binds its very tenure. Two owners stand under one attachment and one tenure of shard 9: one at endpoint 1, which slot 1 lists under shard 9, and one at endpoint 0, which slot 0 lists under shard 7. Both READYs name shard 9 and that tenure, which slot 1's client binds. Each poll of endpoint 0's client then finds the table bound to its session's tenure, the state in which a poll clears a withheld session; eight rounds later an INVALIDATED of endpoint 0's session is still dropped and counted unrouted, with no late result, and endpoint 0 keeps its slot's fault. A client that withholds the session at its READY and lets the poll's route check clear the mark takes the frame.
#[test]
fn a_session_of_another_slots_shard_stays_withheld_where_the_table_binds_its_tenure() {
    owners(0x8236, &two_slots(), 2, 2, |mut scene| {
        scene.launch(1, DECLARED);
        scene.until(4_000, "slot 1's owner serves", |scene| scene.serves(1));
        scene.launch_as(0, DECLARED, attachment(1, DECLARED));
        scene.until(4_000, "endpoint 0's READY", |scene| {
            scene.rows()[0].session.active.is_some()
        });
        let owner = named(1, DECLARED);
        let active = scene.rows()[0].session.active.expect("an active session");
        assert_eq!(
            (active.shard, active.tenure),
            (shard(SHARDS[1]), owner),
            "the premise: endpoint 0's session is of slot 1's shard at the tenure slot 1's client binds"
        );
        assert_eq!(
            scene.routes.route(shard(SHARDS[1])),
            Some(HighWater::Bound(owner)),
            "the premise: the table binds that tenure"
        );
        for _ in 0..8 {
            scene.round();
        }
        let client = scene.driver.client_of(0);
        let epoch = client.session_epoch().expect("an active session");
        let session = (active.owner_nonce, client.boot_nonce(), epoch);
        let counted = an_unasked_response_at_endpoint_0(&mut scene, session);
        assert_eq!(
            counted,
            (1, 0),
            "the unrouted frames and the late results of the round that took the response"
        );
        let row = scene.rows()[0];
        assert_eq!((row.admitted, row.fault), (false, Some(shard(SHARDS[1]))));
        the_declared_owner_serves(&mut scene, "beside a withheld session of its own tenure");
    });
}

/// Queues on `endpoint`'s link a HOLDER of shard 9 that the owner's key seals and no session carries, naming `tenure`, takes one round, and returns how many frames that round's polls counted as unrouted.
fn a_holder_of_shard_9_at(scene: &mut Owners<'_>, endpoint: usize, tenure: Tenure) -> u64 {
    let before = scene.driver.unrouted();
    let holder = sealed_holder_of(shard(SHARDS[1]), tenure);
    scene.cells[endpoint].net.borrow_mut().inject(0, &holder);
    scene.round();
    scene.driver.unrouted() - before
}

/// A slot's route is raised by ownership frames on its own endpoints' links alone. Slot 1's declared owner serves shard 9 at endpoint 1, at generation 1 behind no earlier attempt. A HOLDER of shard 9 comes in on the link of endpoint 0, which slot 0 lists under shard 7 and where no owner stands: it names a host of its own at the declared owner's `(g, a)` or one attempt above it, ahead of the declared owner's READY or behind it. In each of the four the client of endpoint 0 drops the HOLDER and counts it unrouted, endpoint 0 holds no fault and no session, the route of shard 9 is bound to the declared owner's tenure, and slot 1's put, get and invalidate end by endpoint 1. A client that hands the routes the ownership frame of any shard, also one that checks the shard of a READY alone, leaves that route a Conflict at the equal `(g, a)` and a candidate of the other host above it, and slot 1's put ends `OwnerUnavailable`.
#[test]
fn a_holder_of_another_slots_shard_at_or_above_its_owners_tenure_leaves_that_owner_the_route() {
    use crate::net::client::route::tests::tenure;
    let orders = [(1, true), (1, false), (2, true), (2, false)];
    for (case, (a, ahead)) in orders.into_iter().enumerate() {
        let what = format!(
            "a HOLDER one attempt {} the owner's, {} its READY",
            if a == 1 { "level with" } else { "above" },
            if ahead { "ahead of" } else { "behind" }
        );
        owners(0x8246 + case as u64, &two_slots(), 2, 1, |mut scene| {
            // Generation 1 at the epoch `2 × a`, which is the declared owner's for `a` of 1, under a host that is no owner's.
            let other = tenure(1, a, 0x5A);
            let mut counted = 0;
            if ahead {
                counted += a_holder_of_shard_9_at(&mut scene, 0, other);
            }
            scene.launch(1, DECLARED);
            scene.until(4_000, "the declared owner's READY", |scene| {
                scene.rows()[1].session.active.is_some()
            });
            if !ahead {
                counted += a_holder_of_shard_9_at(&mut scene, 0, other);
            }
            the_declared_owner_serves(&mut scene, &what);
            let row = scene.rows()[0];
            assert_eq!(
                (row.admitted, row.fault, row.session.activations),
                (false, None, 0),
                "{what}: an ownership frame alone sets no fault and opens no session"
            );
            assert_eq!(
                counted, 1,
                "{what}: the frames the round that took the HOLDER counted as unrouted"
            );
        });
    }
}

/// The control beside the case above: a HOLDER on the link of an endpoint that the shard's own slot lists raises that shard's route. Slot 1's declared owner serves shard 9 at endpoint 1, and a HOLDER of shard 9 that names another host one attempt above the owner's tenure comes in on endpoint 1's link: the client takes it, no frame counts as unrouted, and the route of shard 9 is a candidate of the tenure the HOLDER names. A client that drops the ownership frame of its own slot's shard leaves the route bound to the owner's tenure.
#[test]
fn a_holder_of_the_endpoints_own_slots_shard_above_the_serving_tenure_raises_the_route() {
    use crate::net::client::route::tests::tenure;
    owners(0x8256, &two_slots(), 2, 1, |mut scene| {
        scene.launch(1, DECLARED);
        scene.until(4_000, "slot 1's owner serves", |scene| scene.serves(1));
        let other = tenure(1, 2, 0x5A);
        let counted = a_holder_of_shard_9_at(&mut scene, 1, other);
        assert_eq!(
            scene.routes.route(shard(SHARDS[1])),
            Some(HighWater::Candidate(other)),
            "the route of slot 1's shard behind a HOLDER on its own endpoint's link at a higher tenure"
        );
        assert_eq!(counted, 0, "the frames the round counted as unrouted");
    });
}

/// Silence is judged for each endpoint by its own datagrams. Both slots serve. Gets of a 200,000-byte object follow one another at slot 0's endpoint, whose datagrams keep arriving, when slot 1's owner stops answering and a short get of slot 1 expires in silence: slot 1's record leaves up at its silence deadline while slot 0's gets complete, and slot 0's record stays up. A count of accepted datagrams kept for the driver as a whole, or read from the first endpoint for every operation, would read slot 0's datagrams as word of slot 1's owner and keep its record up.
#[test]
fn an_endpoints_silence_is_judged_by_its_own_datagrams_while_another_endpoints_arrive() {
    owners(0x511E, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        assert_eq!(scene.put(key(101), 1, b"short").outcome, Outcome::Published);
        let object = payload(200_000, 5);
        assert_eq!(scene.put(key(100), 1, &object).outcome, Outcome::Published);
        let mut busy = scene.submit(key(100), Request::Get, &[], 400_000);
        scene.round();
        scene.round();
        scene.cells[1].silent = true;
        let short = scene.submit(key(101), Request::Get, &[], 2_000);
        let (mut expired, mut read) = (None, 0);
        for _ in 0..140 {
            if !scene.driver.record_of(1).up() {
                break;
            }
            scene.round();
            if let Taken::Done(ended) = scene.driver.take(busy) {
                assert_eq!(
                    (ended.outcome, ended.endpoint),
                    (Outcome::Complete, Some(0))
                );
                assert_eq!(ended.bytes(), object, "slot 0's get read other bytes");
                read += 1;
                busy = scene.submit(key(100), Request::Get, &[], 400_000);
            }
            if expired.is_none()
                && let Taken::Done(ended) = scene.driver.take(short)
            {
                expired = Some(ended.outcome);
            }
        }
        assert_eq!(expired, Some(Outcome::Expired));
        assert!(
            !scene.driver.record_of(1).up(),
            "the silent owner's record stayed up"
        );
        assert!(
            scene.driver.record_of(0).up(),
            "one endpoint's silence took another endpoint's record down"
        );
        assert!(
            read > 0,
            "no get of slot 0 completed while slot 1 was silent"
        );
    });
}

/// A sent invalidate ends at the activating READY of its own endpoint alone. Slot 1's owner holds an invalidate it does not answer yet when slot 0's owner starts and its endpoint's session becomes active: the invalidate at endpoint 1 stays pending across that READY, and once slot 1's owner answers it ends `Acknowledged` by endpoint 1. A turn that ended every sent invalidate at any endpoint's activating READY, or that read the first endpoint's READY for every operation, would end it `Failed`.
#[test]
fn a_sent_invalidate_stays_pending_across_another_endpoints_activating_ready() {
    owners(0x1A7E, &two_slots(), 2, 2, |mut scene| {
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "slot 1's owner serves", |scene| scene.serves(1));
        scene.cells[1].silent = true;
        let asked = Request::Invalidate { low: 1, high: 1 };
        let pending = scene.submit(key(101), asked, &[], 2_000_000);
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.until(4_000, "slot 0's owner serves", |scene| scene.serves(0));
        assert!(
            scene.cells[1].keys.contains(&key(101)),
            "the invalidate was not sent ahead of the other endpoint's READY"
        );
        assert!(
            matches!(scene.driver.take(pending), Taken::Pending),
            "another endpoint's activating READY ended the invalidate"
        );
        scene.cells[1].silent = false;
        let ended = scene.end(pending, 4_000);
        assert_eq!(
            (ended.outcome, ended.endpoint),
            (Outcome::Acknowledged, Some(1))
        );
    });
}

/// A send that one endpoint's link refuses holds no INVALIDATE of another endpoint. Two slots list one endpoint each, and both owners serve. Slot 0's owner then takes no turn, and 64 invalidates of slot 0's key, each under an interval of its own, fill its link. An invalidate of slot 0's key, two of slot 1's keys and a second of slot 0's key are submitted in that order. The turn behind them leaves the first unsent, which endpoint 0's link refuses, sends the two of slot 1, whose link has room, in submit order, the earlier under the lower request field of endpoint 1's client, and leaves the last waiting, held back with no send offered: endpoint 0's link refuses one send in that turn. The two end `Acknowledged` by endpoint 1 while slot 0's owner still takes no turn. One stop for a whole pass, set by endpoint 0's refusal, leaves the invalidates of slot 1 unsent in that turn and in each turn in which the first still waits. A lift that cleared an endpoint's mark with the stops for the engine's room, which each INVALIDATE endpoint 1's link took makes, has the last invalidate offered as well, and endpoint 0's link refuses two sends.
#[test]
fn an_invalidate_one_endpoint_s_transport_refused_stops_no_invalidate_of_another_endpoint() {
    owners_of(72, 0x570C, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        scene.round();
        scene.cells[0].silent = true;
        let own = |n: u64| Request::Invalidate { low: n, high: n };
        let filling: Vec<OperationId> = (0..64)
            .map(|n| scene.submit(key(100), own(n), &[], 400_000))
            .collect();
        scene.round();
        assert!(
            (filling.iter()).all(|id| scene.driver.admitted_us(*id).is_some()),
            "premise: endpoint 0's link took the 64 INVALIDATEs that fill it"
        );
        let standing = scene.cells[0].net.borrow().pending(1);
        assert_eq!(standing, 64, "premise: a full link toward slot 0's owner");
        let refused = scene.submit(key(100), own(64), &[], 400_000);
        let others = [101, 103].map(|n| scene.submit(key(n), own(0), &[], 400_000));
        let behind = scene.submit(key(100), own(65), &[], 400_000);
        let refusals = |scene: &Owners<'_>| scene.cells[0].net.borrow().report(1).full;
        let (now, refused_before) = (scene.now(), refusals(&scene));
        scene.round();
        assert_eq!(
            [refused, others[0], others[1], behind].map(|id| scene.driver.admitted_us(id)),
            [None, Some(now), Some(now), None],
            "the turn behind an INVALIDATE that endpoint 0's link refuses and two of endpoint 1's slot"
        );
        assert_eq!(
            refusals(&scene) - refused_before,
            1,
            "the sends endpoint 0's full link refused in that turn: the first invalidate's alone"
        );
        let sent: Vec<([u8; 32], u64)> = scene.cells[1].invalidates.iter().copied().collect();
        assert_eq!(
            sent,
            [(key(101), 1), (key(103), 2)],
            "endpoint 1's two INVALIDATEs left in submit order under its client's first two request fields"
        );
        for other in others {
            let ended = scene.end(other, 400);
            assert_eq!(
                (ended.outcome, ended.endpoint),
                (Outcome::Acknowledged, Some(1))
            );
        }
        scene.cells[0].silent = false;
        for id in filling.into_iter().chain([refused, behind]) {
            let ended = scene.end(id, 4_000);
            assert_eq!(
                (ended.outcome, ended.endpoint),
                (Outcome::Acknowledged, Some(0))
            );
        }
    });
}

/// A client's refusal for its spent request numbers is no refused send, and it stops no INVALIDATE offer of its turn. Slot 0 lists endpoints 0 and 1, and an owner stands at each under one tenure of the slot's shard, so both clients hold a session the slot's route admits: a deployment gives a tenure to one host, and the scene holds the walk alone. The count of invalidate request fields of endpoint 0's client stands at its last value, `u64::MAX`. Three invalidates of three keys are submitted together. The turn behind them offers each to endpoint 0, whose client refuses it with nothing sent, and then to endpoint 1, whose client sends it: all three are admitted in that turn, their INVALIDATEs leave toward endpoint 1 under its client's first three request fields in submit order, none leaves toward endpoint 0, and endpoint 1's owner acknowledges each. A pass that takes the refusal for spent request numbers for the refused send that ends the endpoint's offers holds the second and the third at endpoint 0, unoffered to endpoint 1, and admits the first alone in that turn.
#[test]
fn each_invalidate_behind_one_refused_for_spent_request_numbers_is_offered_to_the_next_endpoint() {
    owners(0x5BE3, &one_slot(&[0, 1]), 2, 2, |mut scene| {
        let tenured = (SHARDS[0], 1, 0);
        scene.launch(0, tenured);
        scene.launch_as(1, tenured, attachment(0, tenured));
        scene.until(400, "both endpoints serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        scene.driver.client_mut().seed_invalidate_request(u64::MAX);
        let asked = Request::Invalidate { low: 1, high: 1 };
        let ids = [100, 101, 102].map(|n| scene.submit(key(n), asked, &[], 400_000));
        let now = scene.now();
        scene.round();
        assert_eq!(
            ids.map(|id| scene.driver.admitted_us(id)),
            [Some(now); 3],
            "the next endpoint admits each in the turn that offers it"
        );
        let sent: Vec<([u8; 32], u64)> = scene.cells[1].invalidates.iter().copied().collect();
        assert_eq!(
            sent,
            [(key(100), 1), (key(101), 2), (key(102), 3)],
            "the three INVALIDATEs left toward the next endpoint in submit order under its client's first three request fields"
        );
        assert!(
            scene.cells[0].invalidates.is_empty(),
            "an INVALIDATE left toward the endpoint whose client had spent its request numbers"
        );
        for id in ids {
            let ended = scene.end(id, 400);
            assert_eq!(
                (ended.outcome, ended.endpoint),
                (Outcome::Acknowledged, Some(1))
            );
        }
    });
}

/// The silent former owner receives the first invalidate. The standby's higher-tenure READY admits the queued invalidate for the same key and interval in that turn. The standby acknowledges the second; the first ends `Failed` within one turn of READY and before its deadline. Each endpoint receives one invalidate.
fn the_invalidate_behind_a_takeover(former: usize) {
    let standby = 1 - former;
    owners(0x1A7F, &a_pair_and_one()[..1], 2, 2, |mut scene| {
        scene.launch(former, (SHARDS[0], 1, 0));
        scene.until(400, "the owner serves", |scene| scene.serves(former));
        scene.cells[former].silent = true;
        let asked = Request::Invalidate { low: 1, high: 1 };
        let deadline_us = scene.now() + 400_000;
        let first = scene.submit(key(100), asked, &[], 400_000);
        scene.round();
        assert_eq!(
            scene.cells[former].invalidates.len(),
            1,
            "the first invalidate was not sent to the owner"
        );
        let second = scene.submit(key(100), asked, &[], 400_000);
        scene.launch(standby, (SHARDS[0], 2, 0));
        scene.until(2_000, "the standby's READY", |scene| scene.serves(standby));
        let ready_us = scene.now() - ROUND_US;
        assert_eq!(
            scene.driver.admitted_us(second),
            Some(ready_us),
            "the second leaves in the turn of the standby's READY, with the former owner at endpoint {former}"
        );
        let failed = scene.end(first, 2);
        assert!(
            failed.decided_us <= ready_us + ROUND_US && failed.decided_us < deadline_us,
            "the first ended at {} behind the READY at {ready_us}",
            failed.decided_us
        );
        assert_eq!(
            (failed.outcome, failed.status, failed.endpoint),
            (Outcome::Failed, None, None),
            "the invalidate sent to the former owner"
        );
        let ended = scene.end(second, 210);
        assert_eq!(
            (ended.outcome, ended.endpoint),
            (Outcome::Acknowledged, Some(standby as u32)),
            "the invalidate behind the takeover, with the former owner at endpoint {former}"
        );
        assert_eq!(
            (
                scene.driver.record_of(former).up(),
                scene.driver.record_of(standby).up()
            ),
            (false, true),
            "the records of the former owner and of the endpoint that holds the route"
        );
        let sent = |endpoint: usize| scene.cells[endpoint].invalidates.len();
        assert_eq!(
            (sent(former), sent(standby)),
            (1, 1),
            "an invalidate left toward another endpoint than its own, or twice"
        );
    });
}

#[test]
fn an_invalidate_behind_one_pending_at_the_former_owner_goes_to_the_endpoint_that_holds_the_route()
{
    for former in [0, 1] {
        the_invalidate_behind_a_takeover(former);
    }
}

/// Each endpoint's client matches INVALIDATED replies independently, even under the same tenure. The driver counts endpoint 1's reply to the cancelled invalidate once in `late_results`; endpoint 0's invalidate with the same key, interval, and request field expires at its deadline.
#[test]
fn an_invalidated_acknowledges_no_invalidate_of_its_key_interval_and_request_field_at_another_endpoint()
 {
    use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};
    owners(0x1A81, &one_slot(&[0, 1]), 2, 2, |mut scene| {
        let tenured = (SHARDS[0], 1, 0);
        scene.launch(0, tenured);
        scene.launch_as(1, tenured, attachment(0, tenured));
        scene.until(400, "both endpoints serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        scene.driver.client_mut().seed_invalidate_request(u64::MAX);
        let rule = Rule::new(Selector::Kind(Kind::Invalidated), Effect::Delay(30));
        let chain = Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
        scene.cells[1].net.borrow_mut().set_rules(chain);
        let asked = Request::Invalidate { low: 1, high: 1 };
        let first = scene.submit(key(100), asked, &[], 400_000);
        scene.round();
        assert!(
            scene.driver.cancel(first),
            "a sent invalidate takes a cancel"
        );
        assert_eq!(scene.end(first, 1).outcome, Outcome::Cancelled);
        scene.driver.client_mut().seed_invalidate_request(0);
        scene.cells[0].silent = true;
        let deadline_us = scene.now() + 400_000;
        let second = scene.submit(key(100), asked, &[], 400_000);
        scene.round();
        assert_eq!(
            (
                scene.cells[1].invalidates.len(),
                &scene.cells[0].invalidates
            ),
            (1, &scene.cells[1].invalidates),
            "the premise: each endpoint was sent one invalidate of the key, both under one request field"
        );
        for _ in 0..60 {
            scene.round();
        }
        assert!(
            matches!(scene.driver.take(second), Taken::Pending),
            "an INVALIDATED that another endpoint's client received acknowledged the invalidate"
        );
        let late = scene.driver.counters().late_results;
        assert_eq!(
            late, 1,
            "endpoint 1's INVALIDATED, dropped and counted once"
        );
        let ended = scene.end(second, 4_000);
        assert_eq!(
            (ended.outcome, ended.endpoint, ended.decided_us),
            (Outcome::Expired, None, deadline_us),
            "the invalidate pending at endpoint 0"
        );
    });
}

/// The standby's higher-tenure READY fails the invalidate pending at the former owner. For the same key and interval, the driver admits the third invalidate on the turn it accepts the standby's INVALIDATED for the second.
#[test]
fn behind_a_takeover_a_third_invalidate_waits_for_the_one_at_the_standby_and_the_former_owner_s_ends_failed()
 {
    use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};
    owners(0x1A82, &a_pair_and_one()[..1], 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.until(400, "the owner serves", |scene| scene.serves(0));
        scene.cells[0].silent = true;
        let asked = Request::Invalidate { low: 1, high: 1 };
        let first = scene.submit(key(100), asked, &[], 400_000);
        scene.round();
        scene.launch(1, (SHARDS[0], 2, 0));
        scene.until(2_000, "the standby's READY", |scene| scene.serves(1));
        let failed = scene.end(first, 2);
        assert_eq!(
            (failed.outcome, failed.endpoint),
            (Outcome::Failed, None),
            "the invalidate at the endpoint the route moved from"
        );
        let rule = Rule::new(Selector::Kind(Kind::Invalidated), Effect::Delay(30));
        let chain = Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
        scene.cells[1].net.borrow_mut().set_rules(chain);
        let second = scene.submit(key(100), asked, &[], 400_000);
        scene.round();
        let third = scene.submit(key(100), asked, &[], 400_000);
        let sent = |scene: &Owners<'_>| [0, 1].map(|at| scene.cells[at].invalidates.len());
        for _ in 0..20 {
            scene.round();
            assert_eq!(
                (sent(&scene), scene.driver.admitted_us(third)),
                ([1, 1], None),
                "the third left while the second stood at the endpoint that holds the route"
            );
            assert!(
                matches!(scene.driver.take(second), Taken::Pending),
                "the premise: the second stands at the standby"
            );
        }
        let ended = scene.end(second, 40);
        assert_eq!(
            (ended.outcome, ended.endpoint),
            (Outcome::Acknowledged, Some(1)),
            "the second, at the endpoint that holds the route"
        );
        assert_eq!(
            (sent(&scene), scene.driver.admitted_us(third)),
            ([1, 2], Some(ended.decided_us)),
            "the third leaves toward the endpoint that holds the route in the turn that ends the second"
        );
        let last = scene.end(third, 40);
        assert_eq!(
            (last.outcome, last.endpoint, sent(&scene)),
            (Outcome::Acknowledged, Some(1), [1, 2]),
            "the third, behind the second"
        );
    });
}

/// When the route's tenure rises above every endpoint tenure in the slot, the driver marks the in-flight invalidate `Failed` on the next turn. In that turn, the driver starts `Standing::Opening` and refuses a second invalidate for the same key and interval with `OwnerUnavailable`.
#[test]
fn a_sent_invalidate_ends_failed_where_no_endpoint_of_its_slot_holds_the_route_and_the_next_ends_unsent()
 {
    use crate::failover::route::HighWater;
    use crate::net::ownership::{ActivatedEpoch, Tenure};
    owners(0x1A80, &a_pair_and_one()[..1], 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (11, 1, 0));
        scene.until(4_000, "both READYs", |scene| {
            scene.serves(0) && scene.rows()[1].fault == Some(shard(11))
        });
        scene.cells[0].silent = true;
        let asked = Request::Invalidate { low: 1, high: 1 };
        let first = scene.submit(key(100), asked, &[], 400_000);
        scene.round();
        assert_eq!(
            scene.cells[0].invalidates.len(),
            1,
            "the first invalidate was not sent to the owner"
        );
        let Some(HighWater::Bound(tenure)) = scene.routes.route(shard(SHARDS[0])) else {
            panic!("slot 0's route is bound");
        };
        let above = Tenure {
            epoch: ActivatedEpoch::new(tenure.epoch.get() + 2).expect("an even epoch"),
            ..tenure
        };
        let raised = scene.routes.admit(shard(SHARDS[0]), above, || None);
        assert!(raised, "a response at a higher tenure raises the route");
        let raised_us = scene.now();
        let second = scene.submit(key(100), asked, &[], 40_000);
        let failed = scene.end(first, 1);
        assert_eq!(
            (failed.outcome, failed.endpoint, failed.decided_us),
            (Outcome::Failed, None, raised_us),
            "the turn behind the route's rise ends the sent invalidate"
        );
        let opening = Standing::Opening {
            began_us: raised_us,
        };
        assert_eq!(
            scene.driver.record_of(0).standing,
            opening,
            "the ending opens in its turn"
        );
        let Taken::Done(refused) = scene.driver.take(second) else {
            panic!("the turn that ends the first offers the second");
        };
        assert_eq!(
            (refused.outcome, refused.endpoint, refused.decided_us),
            (Outcome::OwnerUnavailable, None, raised_us),
            "no endpoint of the slot holds the route"
        );
        assert_eq!(
            scene.cells[0].invalidates.len() + scene.cells[1].invalidates.len(),
            1,
            "the second invalidate was sent"
        );
    });
}

/// The READY check holds at every activating READY of one endpoint, in both directions, and runs ahead of the offers of the turn that takes the READY. The slot's one endpoint is admitted under the slot's shard and serves a put. Its owner stops, an owner of shard 11 starts at the address, and the driver opens a new session, which the test's hook asks of the policy as a get ended by its session would. Six gets are submitted then: the standing session admits requests until a READY replaces it and the engine holds four, so four are sent under it and two wait for room. The READY that activates the new session names shard 11, so the endpoint holds the slot's fault and is no longer admitted; the two gets that waited are offered in that READY's own turn, behind the check, and end `OwnerUnavailable` by no endpoint in that turn with no frame of their keys on the link. The return runs through the production path, with no hook behind that READY. Once the endpoint's record reads up again under its fault, that owner stops and an owner of the slot's shard starts at a higher tenure. One put passes the faulted endpoint over and ends `OwnerUnavailable`; it shows the endpoint's policy an unrouted refusal, the policy opens a session one opening time later, and that session's READY names the declared shard: within twice the opening time of that put the endpoint is admitted again with no fault, and the slot's next put ends `Published` by it.
#[test]
fn an_endpoints_admission_follows_each_activating_ready_in_both_directions() {
    let slots = &a_pair_and_one()[..1];
    let slot = [Slot {
        endpoints: &[0],
        ..slots[0]
    }];
    owners(0x0B07, &slot, 1, 3, |mut scene| {
        let verdict = |scene: &Owners<'_>| {
            let row = scene.rows()[0];
            (row.admitted, row.fault, row.session.activations)
        };
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.until(400, "the first READY", |scene| scene.serves(0));
        assert_eq!(verdict(&scene), (true, None, 1));
        assert_eq!(scene.put(key(100), 1, b"first").outcome, Outcome::Published);

        scene.kill(0);
        scene.launch(0, (11, 1, 0));
        let now = scene.now();
        scene.driver.lose_session(now);
        let asked: [OperationId; 6] = std::array::from_fn(|at| {
            let first = if at < 4 { 102 } else { 100 + 2 * at as u8 };
            scene.submit(key(first), Request::Get, &[], 400_000)
        });
        scene.until(400, "the READY of the owner of another shard", |scene| {
            scene.rows()[0].session.activations == 2
        });
        assert_eq!(verdict(&scene), (false, Some(shard(11)), 2));
        for id in &asked[4..] {
            let Taken::Done(refused) = scene.driver.take(*id) else {
                panic!("a get that waited outlived the turn that took the READY of another shard");
            };
            assert_eq!(
                (refused.outcome, refused.endpoint),
                (Outcome::OwnerUnavailable, None)
            );
        }
        for id in &asked[..4] {
            let Taken::Done(replaced) = scene.driver.take(*id) else {
                panic!("a get of the replaced session outlived its READY");
            };
            assert_eq!(
                (replaced.outcome, replaced.endpoint),
                (Outcome::Failed, None)
            );
        }
        let sent = |first| scene.cells[0].keys.contains(&key(first));
        assert!(sent(102), "no get was sent under the standing session");
        assert!(
            !sent(108) && !sent(110),
            "a request was sent to the endpoint under its slot's fault"
        );

        let bound = 2 * OPEN_US / ROUND_US;
        scene.until(bound, "the faulted endpoint's record reads up", |scene| {
            scene.driver.record_of(0).up()
        });
        assert_eq!(verdict(&scene).1, Some(shard(11)));
        scene.kill(0);
        scene.launch(0, (SHARDS[0], 2, 0));
        let passed = scene.put(key(102), 1, b"third");
        assert_eq!(
            (passed.outcome, passed.endpoint),
            (Outcome::OwnerUnavailable, None)
        );
        scene.until(
            bound,
            "the endpoint that returns under the declared shard is admitted within twice the opening time",
            |scene| scene.serves(0),
        );
        let (admitted, fault, _) = verdict(&scene);
        assert_eq!((admitted, fault), (true, None));
        let served = scene.put(key(104), 1, b"fourth");
        assert_eq!(
            (served.outcome, served.endpoint),
            (Outcome::Published, Some(0))
        );
    });
}

/// An endpoint that names another shard again keeps its fault, and the driver opens a session with it at most once an opening time, whatever the count of requests that pass it over. The slot's one endpoint announces shard 11 from its first READY. Over four opening times a get of the slot is submitted in every round: each ends `OwnerUnavailable` by no endpoint in its own turn, and no frame of its key stands on the link. The sessions opened in that window are held to the policy's backoff, worked from its bounds. The window's first get takes the record from up to down for one opening time, 250 rounds, and each later opening stands one opening time and its handshake behind the one before: the READYs fall at rounds 250, 503 and 756 at the earliest, and the fourth past the window's 1,000 rounds. So the window holds three, where a handshake at every offer would open hundreds.
#[test]
fn an_endpoint_that_names_another_shard_again_keeps_its_fault_and_is_opened_once_an_opening_time() {
    let slots = &a_pair_and_one()[..1];
    let slot = [Slot {
        endpoints: &[0],
        ..slots[0]
    }];
    owners(0x0B11, &slot, 1, 1, |mut scene| {
        let opened = |scene: &Owners<'_>| scene.rows()[0].session.activations;
        scene.launch(0, (11, 1, 0));
        scene.until(400, "the first READY", |scene| opened(scene) == 1);
        let window = 4 * OPEN_US / ROUND_US;
        for _ in 0..window {
            let id = scene.submit(key(100), Request::Get, &[], 400_000);
            scene.round();
            let Taken::Done(passed) = scene.driver.take(id) else {
                panic!("a get of the faulted slot outlived its turn");
            };
            assert_eq!(
                (passed.outcome, passed.endpoint),
                (Outcome::OwnerUnavailable, None)
            );
        }
        let row = scene.rows()[0];
        assert_eq!((row.admitted, row.fault), (false, Some(shard(11))));
        let sessions = opened(&scene) - 1;
        assert_eq!(
            sessions, 3,
            "the sessions opened with the faulted endpoint in four opening times"
        );
        assert!(
            scene.cells[0].keys.is_empty(),
            "a request was sent to the endpoint under its slot's fault"
        );
    });
}

/// The declared shard behind two shards no slot declares, over the table of two routes that one slot of one endpoint asks. The build held the declared shard's place, so the table counts one place ahead of any frame. The first undeclared shard, 11, is announced by its owner's READY, whose put ends `OwnerUnavailable` and whose owner then stops, or, with `holder`, by a HOLDER the owner's key seals while no session is bound and no owner stands, which the client drops and counts unrouted. Either way the driver's client gives shard 11 no place and no route. A frame of no session then brings shard 11 to the table from outside the driver, as a client that no driver built hands it one, and it takes the spare place. An owner of shard 12 then starts: its READY names the slot's fault and reaches no route, and its put ends `OwnerUnavailable`. The table has refused no frame until a frame of no session brings shard 12 from outside, which the full table refuses a route. That owner stops and an owner of the declared shard starts: its READY finds the held place, the endpoint is admitted within twice the opening time, a put is `Published` by it and a get reads the put's bytes. Of the three keys only the last one's frames stood on the link, the table counts its two places and at least one refused frame. A build that held no place counts none behind the build and leaves shards 11 and 12 the two places: the declared shard's READY is refused, its row reads admitted, and the last put ends `OwnerUnavailable`. A client that hands the routes the frame of any shard gives shard 11 the spare place itself.
fn the_declared_shard_behind_two_others(seed: u64, holder: bool) {
    use crate::failover::route::{FrameKind, HolderFrame};
    let slot = [Slot {
        shard: shard(SHARDS[0]),
        endpoints: &[0],
    }];
    owners(seed, &slot, 1, 3, |mut scene| {
        let table = |scene: &Owners<'_>| (scene.routes.held(), scene.routes.capacity());
        assert_eq!(table(&scene), (1, 2), "places held behind the build");
        let verdict = |scene: &Owners<'_>| {
            let row = scene.rows()[0];
            (row.admitted, row.fault)
        };
        let unserved = |scene: &mut Owners<'_>, first: u8| {
            let passed = scene.put(key(first), 1, b"undeclared");
            assert_eq!(
                (passed.outcome, passed.endpoint),
                (Outcome::OwnerUnavailable, None),
                "the put of key {first}"
            );
        };
        let bound = 2 * OPEN_US / ROUND_US;
        // A frame of no session that reaches the table from outside the driver, as a client that no driver built hands it one: a candidate of shard `number`. `None` where the full table refuses it a route.
        let outside = |scene: &Owners<'_>, number: u32| {
            let frame = HolderFrame {
                tenure: crate::net::client::route::tests::tenure(1, 1, 1),
                kind: FrameKind::Candidate,
            };
            scene.routes.observe(shard(number), frame)
        };
        if holder {
            let before = scene.driver.unrouted();
            scene.holder(0, 11);
            scene.round();
            assert_eq!(
                scene.driver.unrouted() - before,
                1,
                "the frames the round that took the HOLDER counted as unrouted"
            );
            assert_eq!(scene.rows()[0].session.activations, 0);
        } else {
            scene.launch(0, (11, 1, 0));
            scene.until(bound, "the READY of shard 11", |scene| {
                verdict(scene) == (false, Some(shard(11)))
            });
            unserved(&mut scene, 100);
            scene.kill(0);
        }
        assert_eq!(
            (table(&scene), scene.routes.route(shard(11))),
            ((1, 2), None),
            "the driver's client gave shard 11 a place"
        );
        assert!(
            outside(&scene, 11).is_some(),
            "the table refused shard 11 its spare place"
        );
        assert_eq!(table(&scene), (2, 2), "shard 11 took the spare place");
        scene.launch(0, (12, 1, 0));
        scene.until(bound, "the READY of shard 12", |scene| {
            verdict(scene) == (false, Some(shard(12)))
        });
        unserved(&mut scene, 102);
        scene.kill(0);
        assert_eq!(
            scene.routes.refused(),
            0,
            "the driver's client handed the table a frame of shard 12"
        );
        assert_eq!(
            outside(&scene, 12),
            None,
            "the full table gave shard 12 a route"
        );
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.until(bound, "the READY of the declared shard", |scene| {
            scene.serves(0)
        });
        assert_eq!(verdict(&scene), (true, None));
        let [put, get, _] = serve(&mut scene, key(104), b"declared");
        assert_eq!(
            (put.outcome, put.endpoint),
            (Outcome::Published, Some(0)),
            "the put behind the READY of the declared shard"
        );
        assert_eq!((get.outcome, get.endpoint), (Outcome::Complete, Some(0)));
        assert_eq!(get.bytes(), b"declared");
        assert_eq!(
            scene.cells[0].keys,
            BTreeSet::from([key(104)]),
            "the keys an owner was asked"
        );
        assert_eq!(table(&scene), (2, 2), "a place was counted twice");
        assert!(
            scene.routes.refused() >= 1,
            "the table refused shard 12 no frame"
        );
        assert_eq!(scene.routes.route(shard(12)), None);
    });
}

#[test]
fn an_endpoint_that_announces_two_undeclared_shards_and_then_its_slots_shard_serves_the_slot() {
    the_declared_shard_behind_two_others(0x0B21, false);
}

#[test]
fn a_holder_of_one_undeclared_shard_and_a_ready_of_another_leave_the_declared_shard_its_route() {
    the_declared_shard_behind_two_others(0x0B22, true);
}

/// A faulted endpoint's openings hasten no one. Slot 0 lists endpoints 0 and 1: the owner at endpoint 0 announces shard 11 and holds the slot's fault, and no owner stands at endpoint 1. A get of the slot is submitted in every round, so endpoint 0's record leaves up once an opening time; the standby's record still counts its failed openings up to three and reads down behind them, as it does beside an owner that serves. A reset of the slot's other peers at each of those leavings would hold the standby's count below three and open it every other opening time for as long as the fault stands.
#[test]
fn a_faulted_endpoints_openings_leave_its_slots_standby_to_its_backoff() {
    owners(0xFA17, &a_pair_and_one(), 3, 1, |mut scene| {
        scene.launch(0, (11, 1, 0));
        scene.until(400, "the READY of another shard", |scene| {
            scene.rows()[0].fault.is_some()
        });
        let mut rounds = 0;
        while !(scene.driver.record_of(1).failed >= 3 && down(&scene, 1).is_some()) {
            assert!(
                rounds < 8_000,
                "the standby's third opening fails under its own backoff"
            );
            let id = scene.submit(key(100), Request::Get, &[], 400_000);
            scene.round();
            rounds += 1;
            let Taken::Done(passed) = scene.driver.take(id) else {
                panic!("a get of the faulted slot outlived its turn");
            };
            assert_eq!(
                (passed.outcome, passed.endpoint),
                (Outcome::OwnerUnavailable, None)
            );
        }
        assert!(
            scene.rows()[0].session.activations > 3,
            "the faulted endpoint was not opened again meanwhile"
        );
        assert!(
            scene.cells[0].keys.is_empty(),
            "a request was sent to the endpoint under its slot's fault"
        );
    });
}

/// A slot whose successor is no peer of the client. Both slots serve, and a get of a 200,000-byte object is in flight at slot 0's one endpoint when the shard's route is raised above that endpoint's tenure, as the READY of a successor would raise it for a client that listed the successor; this client does not. The get ends `Failed` by no endpoint with no byte: no response of the deposed tenure is admitted behind the raised route. Slot 0's next get, put and invalidate each end `OwnerUnavailable` by no endpoint, no frame of their key leaves toward either owner, and slot 1 goes on serving.
#[test]
fn a_slot_whose_successor_is_no_peer_ends_its_requests_owner_unavailable_and_sends_none_elsewhere()
{
    use crate::failover::route::HighWater;
    use crate::net::ownership::{ActivatedEpoch, Tenure};
    owners(0x0A11, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        let object = payload(200_000, 3);
        assert_eq!(scene.put(key(100), 1, &object).outcome, Outcome::Published);
        let flying = scene.submit(key(100), Request::Get, &[], 400_000);
        scene.round();
        scene.round();
        let Some(HighWater::Bound(tenure)) = scene.routes.route(shard(SHARDS[0])) else {
            panic!("slot 0's route is bound");
        };
        let above = Tenure {
            epoch: ActivatedEpoch::new(tenure.epoch.get() + 2).expect("an even epoch"),
            ..tenure
        };
        let raised = scene.routes.admit(shard(SHARDS[0]), above, || None);
        assert!(raised, "a response at a higher tenure raises the route");
        let ended = scene.end(flying, 400);
        assert_eq!(
            (ended.outcome, ended.status, ended.endpoint),
            (Outcome::Failed, Some(Status::SessionMismatch), None)
        );
        let behind = [
            (Request::Get, Vec::new()),
            (put_of(1, b"behind"), b"behind".to_vec()),
            (Request::Invalidate { low: 1, high: 1 }, Vec::new()),
        ];
        for (asked, bytes) in behind {
            let id = scene.submit(key(102), asked, &bytes, 400_000);
            let ended = scene.end(id, 4);
            assert_eq!(
                (ended.outcome, ended.endpoint),
                (Outcome::OwnerUnavailable, None),
                "{asked:?} of the slot whose successor is unlisted"
            );
        }
        let asked = |cell: &Cell<'_>| cell.keys.contains(&key(102));
        assert!(!asked(&scene.cells[0]) && !asked(&scene.cells[1]));
        let other = scene.put(key(101), 1, b"the other slot");
        assert_eq!(
            (other.outcome, other.endpoint),
            (Outcome::Published, Some(1))
        );
    });
}

/// A datagram of no configured peer reaches no client and is counted. Two datagrams stand on the stranger's link, whose datagrams the transport attributes to no peer, while both slots serve: the turn that receives them counts two strangers, the clients' fetch counters and both sessions stand as they stood, and the hub holds no lease behind the turn. That a stranger's datagram is handed to no port is the hub's Kani proof to show.
#[test]
fn a_strangers_datagrams_reach_no_client_and_are_counted() {
    owners(0x57A6, &two_slots(), 2, 2, |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "both owners serve", |scene| {
            scene.serves(0) && scene.serves(1)
        });
        let before = (scene.rows(), scene.driver.counters());
        assert_eq!(before.1.strangers, 0);
        for _ in 0..2 {
            scene.stranger.borrow_mut().inject(0, &[0x5A; 256]);
        }
        scene.round();
        let counters = scene.driver.counters();
        assert_eq!(counters.strangers, 2);
        assert_eq!((counters.fetch, counters.failed_polls), (before.1.fetch, 0));
        assert_eq!(
            scene.rows(),
            before.0,
            "a stranger's datagram moved a session"
        );
        assert_eq!(scene.driver.hub_held(), 0);
    });
}

/// The hub over two links, with no driver: one datagram stands on each link. The turn's one receive takes both. Port 0's receive is handed the datagram of link 0 alone, as from peer 0, and port 1 is not polled, so the hub still holds link 1's datagram; the end of the turn drops it, and the hub holds no lease and the pool no buffer. In the next turn port 1 is handed link 1's datagram, as from peer 0 as well, and port 0 nothing.
fn the_hub_behind_its_turns() {
    let packets = test_arena(16, 16384);
    let kind = crate::storage::PoolKind::PacketReceive;
    let receive = PacketPool::new(&packets, kind, 8).unwrap();
    let (first, _far, a) = network(64, 8400, 1, Default::default());
    let (second, _other, b) = network(64, 8400, 2, Default::default());
    let hub = Hub::new(Mux::new(vec![first, second]), &receive, 8, 2);
    let mut ports = [0, 1].map(|at| Port::new(&hub, PeerId(at)));
    fn polled<'m>(
        port: &mut Port<'m, Mux<'m>>,
        receive: &PacketPool<'m>,
    ) -> Vec<(u8, Option<PeerId>)> {
        let (mut into, mut meta) = ([None, None], [Received::default(); 2]);
        let got = port.receive(receive, &mut into, &mut meta).unwrap();
        let handed: Vec<_> = (into.iter().flatten())
            .zip(meta)
            .map(|(lease, meta)| (lease.bytes()[0], meta.peer))
            .collect();
        assert_eq!(got, handed.len());
        handed
    }
    a.borrow_mut().inject(0, &[0xA0; 64]);
    b.borrow_mut().inject(0, &[0xB1; 64]);
    assert_eq!(hub.borrow_mut().receive(), 2);
    assert_eq!(polled(&mut ports[0], &receive), [(0xA0, Some(PeerId(0)))]);
    assert_eq!(
        hub.borrow().held(),
        1,
        "the datagram of the port no poll took"
    );
    hub.borrow_mut().finish();
    let behind = (hub.borrow().held(), receive.not_free());
    assert_eq!(behind, (0, 0), "the hub kept a lease behind its turn");
    b.borrow_mut().inject(0, &[0xB2; 64]);
    assert_eq!(hub.borrow_mut().receive(), 1);
    // Behind the hub's receive and ahead of either port's own receive, each port reads the three datagrams drawn so far.
    assert_eq!(ports.each_ref().map(Datagrams::rx_drawn), [3, 3]);
    assert_eq!(polled(&mut ports[0], &receive), []);
    assert_eq!(polled(&mut ports[1], &receive), [(0xB2, Some(PeerId(0)))]);
    hub.borrow_mut().finish();
    assert_eq!(hub.borrow().strangers(), 0);
    // Behind the turn's end each port still gives the draws of the hub's two receives, three datagrams over the two links, whichever port was handed them: the ports' own receives and the hub's `finish` left the count. The ports are read directly; the count's helper holds the hub's transport itself in the owner's scenes.
    assert_eq!(ports.each_ref().map(Datagrams::rx_drawn), [3, 3]);
}

#[test]
fn each_port_hands_the_transport_the_count_of_a_datagram_s_earlier_sends() {
    let packets = test_arena(16, 16384);
    let kind = crate::storage::PoolKind::PacketReceive;
    let receive = PacketPool::new(&packets, kind, 8).unwrap();
    let hub = Hub::new(Counts::default(), &receive, 8, 2);
    let datagram = Outgoing {
        peer: PeerId(0),
        header: &[0; 64],
        payload: [Payload::EMPTY, Payload::EMPTY],
    };
    for at in [0, 1] {
        let sent = Port::new(&hub, PeerId(at)).send_counted(&[datagram; 2], &[0, 3]);
        assert_eq!(sent, Ok(2));
    }
    let seen = Hub::into_transport(hub).0;
    assert_eq!(
        seen,
        [(0, 0), (0, 3), (1, 0), (1, 3)].map(|(peer, resend)| (PeerId(peer), resend))
    );
}

#[test]
fn the_hub_files_each_datagram_for_its_own_port_and_holds_no_lease_behind_a_turn() {
    the_hub_behind_its_turns();
}

/// The control: a hub that keeps what no port took holds the unpolled port's lease behind its turn.
#[test]
#[should_panic(expected = "the hub kept a lease behind its turn")]
fn negative_control_a_hub_that_keeps_an_unpolled_clients_leases_holds_one_behind_its_turn() {
    let _planted = plant(Plant::LeasesKept);
    the_hub_behind_its_turns();
}

/// What a row of the close's table does to one endpoint's link ahead of the close.
type Armed = fn(&mut Net<'_>);

/// One row of the close's table: what it does to each endpoint's link, and the `sent`, the `blocked` and the `failed` of the folded report.
type Closed = ([Armed; 2], u32, bool, Option<Option<i32>>);

/// The close of a driver of two endpoints folds their clients' reports into one and gives the transport back. Each endpoint serves a slot of its own, its owner goes silent, and a get of its slot's key leaves and stays undecided, so each client's close has one CANCEL to send. Each row arms the two links' sends toward their owners and closes the driver: a link takes the CANCEL, refuses it by taking none, or fails the call, with `EIO` or, as too long, with `EMSGSIZE`. The report's `sent` is the count of the links that took, over both clients, which the first row tells from the last client's report alone; `blocked` holds where one client's send was refused though the other's was taken; and `failed` is the last failure in endpoint order, which the third row tells from the last client's own word, none, and the fourth from the first failure. The close returns the driver's transport, which counted a failed call exactly in the rows whose links failed one. Each link stands under a budget of one send call for the close, the one send the close owes it: a second call at a link fails the row with the endpoint and the call's number.
///
/// The case rejects a close that offers a link's failed or refused send a second time, and one that offers it without end, which fails at its second call where it would not return.
#[test]
fn the_close_of_a_driver_of_two_endpoints_folds_their_reports_and_gives_the_transport_back() {
    fn faults(would_block: u64, error: u64) -> Faults {
        Faults {
            would_block,
            error,
            ..Faults::default()
        }
    }
    let takes: Armed = |_| {};
    let refuses: Armed = |net| net.set_faults(1, faults(100, 0));
    let fails: Armed = |net| net.set_faults(1, faults(0, 100));
    let too_long: Armed = |net| net.set_max_len(0);
    let rows: [Closed; 4] = [
        ([takes, takes], 2, false, None),
        ([refuses, takes], 1, true, None),
        ([fails, takes], 1, false, Some(Some(libc::EIO))),
        ([fails, too_long], 0, false, Some(Some(libc::EMSGSIZE))),
    ];
    for (row, (armed, sent, blocked, failed)) in rows.into_iter().enumerate() {
        owners(0xC105E + row as u64, &two_slots(), 2, 2, |mut scene| {
            scene.launch(0, (SHARDS[0], 1, 0));
            scene.launch(1, (SHARDS[1], 1, 0));
            scene.until(4_000, "both owners serve", |scene| {
                scene.serves(0) && scene.serves(1)
            });
            scene.cells.iter_mut().for_each(|cell| cell.silent = true);
            let keys = [key(100), key(101)];
            for key in keys {
                let _pending = scene.submit(key, Request::Get, &[], 400_000);
            }
            scene.until(8, "each get's GET leaves toward its own owner", |scene| {
                (scene.cells.iter().zip(keys)).all(|(cell, key)| cell.keys.contains(&key))
            });
            let now = scene.now();
            let Owners { driver, cells, .. } = scene;
            for (cell, armed) in cells.iter().zip(armed) {
                armed(&mut cell.net.borrow_mut());
            }
            SEND_BUDGET.set(Some(1));
            let (report, transport) = driver.close(now);
            SEND_BUDGET.set(None);
            let folded = PollReport {
                sent,
                blocked,
                failed,
                ..PollReport::default()
            };
            assert_eq!(report, folded, "row {row}: the close's report");
            assert_eq!(
                transport.failed_calls > 0,
                failed.is_some(),
                "row {row}: the failed calls of the returned transport"
            );
        });
    }
}

/// The fold of two clients' close reports, read over reports that no close of a case returns. A report is written as its seven counts in the report's order of fields, its `blocked` beside its `withheld`, its `failed` and its `other_version`; each row is the earlier report and the later, and `folds` holds their fold. Every count holds a value of its own in each report, so a count left out of the sum or summed into another field shows, and a sum that would pass a count's last value is held there. `blocked` holds where either report's send was refused, beside the other report's failure in either order, and `withheld` where either report holds it. `failed` and `other_version` are the later report's where it names one, a failure with no error number among them, and the earlier's where it names none.
///
/// The case rejects a fold that keeps the earlier client's `failed` where both name one, one that leaves a count out of the sum, and one that adds without holding at the count's last value.
#[test]
fn the_fold_of_two_close_reports_sums_each_count_and_keeps_the_later_client_s_word() {
    let report = |(counts, (blocked, withheld), failed, version): ([u32; 7], _, _, _)| PollReport {
        received: counts[0],
        accepted: counts[1],
        sent: counts[2],
        dropped: counts[3],
        unrouted: counts[4],
        blocked,
        failed,
        other_version: version,
        holders: counts[5],
        withheld,
        decided: counts[6],
    };
    let spoken = VERSION;
    let found = |found| Some(OtherVersion { found, spoken });
    let (few, more) = ([1, 2, 3, 4, 5, 6, 7], [10, 20, 30, 40, 50, 60, 70]);
    let (sum, last) = ([11, 22, 33, 44, 55, 66, 77], [u32::MAX; 7]);
    let (eio, bare) = (Some(Some(libc::EIO)), Some(None));
    let (clear, refused, held) = ((false, false), (true, false), (false, true));
    let rows = [
        ((few, clear, eio, found(7)), (more, held, bare, None)),
        ((more, held, bare, found(7)), (few, clear, eio, found(8))),
        ((last, refused, None, None), (few, clear, eio, None)),
        ((few, clear, eio, None), (more, refused, None, None)),
    ];
    let folds = [
        (sum, held, bare, found(7)),
        (sum, held, eio, found(8)),
        (last, refused, eio, None),
        (sum, refused, eio, None),
    ];
    for (row, ((earlier, later), fold)) in rows.into_iter().zip(folds).enumerate() {
        let (earlier, later) = (report(earlier), report(later));
        assert_eq!(folded(earlier, later), report(fold), "row {row}");
    }
}

/// Under a deposed owner's flood each completion reaches its own request. Slot 0 lists its owner at endpoint 0 and, at endpoint 2, the owner of an earlier tenure of its shard; slot 1 lists endpoint 1. A get of a 200,000-byte object is in flight on each slot while eight datagrams a round arrive from the deposed owner's address, which its own client drops. Each get ends `Complete` by its own slot's endpoint with its own object's bytes, and the hub holds no lease behind any turn.
#[test]
fn under_a_deposed_owners_flood_each_completion_reaches_its_own_request() {
    let slots = [
        Slot {
            shard: shard(SHARDS[0]),
            endpoints: &[0, 2],
        },
        two_slots()[1],
    ];
    owners(0xF100D, &slots, 3, 3, |mut scene| {
        scene.launch(2, (SHARDS[0], 1, 0));
        scene.launch(0, (SHARDS[0], 2, 0));
        scene.launch(1, (SHARDS[1], 1, 0));
        scene.until(4_000, "every owner's READY", |scene| {
            (scene.rows().iter()).all(|row| row.admitted && row.session.active.is_some())
        });
        let objects = [payload(200_000, 5), payload(200_000, 6)];
        for (at, object) in objects.iter().enumerate() {
            let stored = scene.put(key(100 + at as u8), 1, object);
            let by = Some(at as u32);
            assert_eq!((stored.outcome, stored.endpoint), (Outcome::Published, by));
        }
        let gets = [100, 101].map(|first| scene.submit(key(first), Request::Get, &[], 400_000));
        let mut ended = [None, None];
        for _ in 0..2_000 {
            for _ in 0..8 {
                scene.cells[2].net.borrow_mut().inject(0, &[0xF1; 512]);
            }
            scene.round();
            assert_eq!(scene.driver.hub_held(), 0, "a lease behind a turn");
            for (ended, id) in ended.iter_mut().zip(gets) {
                if let Taken::Done(terminal) = scene.driver.take(id) {
                    *ended = Some(terminal);
                }
            }
            if ended.iter().all(Option::is_some) {
                break;
            }
        }
        for (at, (ended, object)) in ended.into_iter().zip(objects).enumerate() {
            let ended = ended.expect("each get ends under the flood");
            let by = Some(at as u32);
            assert_eq!((ended.outcome, ended.endpoint), (Outcome::Complete, by));
            assert_eq!(ended.bytes(), object, "get {at} read another object");
        }
    });
}

/// A device control kept past the builder of a scene of several owners holds no pending command, for an owner launched first and for one launched in a killed owner's place, behind a body that returns and behind one that unwinds. Slot 1's owner is launched first. Slot 0's owner is launched, killed and launched again under a higher tenure, and the driver opens a session with that replacement. A put of each slot is then in flight until a write of it is pending at its owner's device, where the owner stops taking turns, so the write stays unexecuted; the body keeps both devices' controls there and ends. A pending command names memory of the scene's arenas, which the builder unmaps as it ends, so the builder drops every launched device's pending commands first, without running them: each kept control holds none, its device is gone, and it has logged no event since. A builder that keeps no registry of the devices its launches make leaves both writes pending at the kept controls.
#[test]
fn a_control_kept_past_a_scene_of_several_owners_holds_no_pending_command() {
    for unwinds in [false, true] {
        let mut kept = Vec::new();
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            owners(0xC0E0, &two_slots(), 2, 3, |mut scene| {
                scene.launch(1, (SHARDS[1], 1, 0));
                scene.launch(0, (SHARDS[0], 1, 0));
                scene.until(4_000, "both owners serve", |scene| {
                    scene.serves(0) && scene.serves(1)
                });
                scene.kill(0);
                scene.launch(0, (SHARDS[0], 2, 0));
                let now = scene.now();
                scene.driver.lose_session(now);
                scene.until(400, "the replacement's READY", |scene| {
                    scene.rows()[0].session.activations == 2
                });
                let object = payload(20_000, 7);
                for first in [100, 101] {
                    let _flying = scene.submit(key(first), put_of(1, &object), &object, 400_000);
                }
                // A round's tick runs ahead of the owner's poll, so a write that poll hands the device is pending behind the round, and it stays so once the owner takes no further turn.
                for at in 0..2 {
                    scene.until(200, "a write pending at the owner's device", |scene| {
                        let control = scene.cells[at].control.as_ref();
                        control.is_some_and(|control| control.pending() > 0)
                    });
                    scene.cells[at].silent = true;
                }
                kept.extend(scene.cells.iter().map(|cell| {
                    let control = cell.control.clone().expect("an owner stands");
                    assert!(
                        control.pending() > 0,
                        "no write is pending at a kept device"
                    );
                    let logged = control.logged();
                    (control, logged)
                }));
                if unwinds {
                    panic!("a body that unwinds with a command pending at each device");
                }
            });
        }));
        assert_eq!(
            ended.is_err(),
            unwinds,
            "the body unwound through its builder exactly where it panics"
        );
        assert_eq!(kept.len(), 2, "the body kept both controls");
        kept.iter().for_each(dropped_unrun);
    }
}

/// The build of a driver for several owners, row by row; every refused row leaves its budget as it was. Over two clients of the fixtures: two slots of one endpoint each under rising shard numbers build, as does one slot of both endpoints in either order, each with a nonce drawn for each client. Refused as `Slots`, with no nonce drawn: an endpoint no slot names, a shard number that repeats, numbers that fall, an endpoint named twice, an endpoint past the clients, and a slot of no endpoint. Refused as `Clients`: no client, and a memory of one board for two clients. A route table of three routes is refused as `Routes` where two slots and two endpoints ask four, which build. A table of those four routes in which three other shards hold a route ahead of the build is refused as `Routes` behind both clients' nonces, since the claim is the build's last refusal and the two declared shards do not fit the one place left, and one in which two do builds. A second client whose window cap is zero is refused by that client's own check behind the first client's nonce, and a budget that held 1,000 bytes ahead of the build holds them behind it. A fill that hands both clients one nonce is refused as `Nonce`.
///
/// The shared receive view, for two clients of four fetch boxes each over 32 buffers, a receive ring of 16 and a batch of 8: a reserve of 24 builds, since the ring and one batch are held once (16 + 8 = 24) and the boxes in sum (4 + 4 = 8 = 32 - 24); a reserve of 23 is refused by the first client's own check of the ring plus its batch, though the boxes fit; and at the reserve of 24, clients of five and four boxes, each within the eight buffers of data, are refused as `Boxes`.
fn the_build_of_a_driver_for_several_owners() {
    let slot = |number, endpoints| Slot {
        shard: shard(number),
        endpoints,
    };
    let wide = Stand {
        buffers: 65 + 48,
        ..STAND
    };
    let build = |clients: &[ClientConfig], slots: &[Slot<'_>], stand: Stand| {
        let config = DriverConfig {
            clients,
            slots,
            key_function: key_number,
            ..config()
        };
        refusal_over(config, &mut EngineBudget::new(1 << 24), stand)
    };
    let two = [client_config(0); 2];
    let apart = [slot(7, &[0]), slot(9, &[1])];
    assert_eq!(build(&two, &apart, wide), (None, 2));
    assert_eq!(build(&two, &[slot(7, &[0, 1])], wide), (None, 2));
    assert_eq!(build(&two, &[slot(7, &[1, 0])], wide), (None, 2));
    let refused: [&[Slot<'_>]; 6] = [
        &[slot(7, &[0])],
        &[slot(7, &[0]), slot(7, &[1])],
        &[slot(9, &[0]), slot(7, &[1])],
        &[slot(7, &[0, 0]), slot(9, &[1])],
        &[slot(7, &[0]), slot(9, &[2])],
        &[slot(7, &[0, 1]), slot(9, &[])],
    ];
    for slots in refused {
        let built = build(&two, slots, wide);
        assert_eq!(built, (Some(DriverError::Slots), 0), "{slots:?}");
    }
    // A count the slots' entries do not add up to is refused ahead of the check's allocation, which at this count would end the process.
    assert!(!slots_stand(&[], usize::MAX) && !slots_stand(&apart, usize::MAX));
    assert_eq!(build(&[], &apart, wide), (Some(DriverError::Clients), 0));
    let one_board = Stand {
        boards: Some(1),
        ..wide
    };
    let built = build(&two, &apart, one_board);
    assert_eq!(built, (Some(DriverError::Clients), 0));
    let routes = |routes| Stand { routes, ..wide };
    assert_eq!(build(&two, &apart, routes(3)).0, Some(DriverError::Routes));
    assert_eq!(build(&two, &apart, routes(4)).0, None);
    // One slot of two endpoints tells the sum from twice the slots and from the product, which are both two.
    let pair = [slot(7, &[0, 1])];
    assert_eq!(build(&two, &pair, routes(2)).0, Some(DriverError::Routes));
    assert_eq!(build(&two, &pair, routes(3)).0, None);
    // A table of the routes the build asks, in which other shards took places ahead of it: with two taken, the two declared shards are held in the two that are left; with three taken, the two declared shards do not fit the one place left, and the claim, the build's last refusal, refuses behind both clients' nonces.
    let taken = |taken| Stand { taken, ..routes(4) };
    assert_eq!(build(&two, &apart, taken(2)).0, None);
    assert_eq!(
        build(&two, &apart, taken(3)),
        (Some(DriverError::Routes), 2),
        "a declared shard with no place left to hold"
    );

    let mut narrow = two;
    narrow[1].caps.window = 0;
    let config = DriverConfig {
        clients: &narrow,
        slots: &apart,
        key_function: key_number,
        ..config()
    };
    let mut budget = EngineBudget::new(1 << 24);
    budget.charge(1_000).expect("a charge ahead of the build");
    let built = refusal_over(config, &mut budget, wide);
    let caps = DriverError::Client(ClientError::Caps);
    assert_eq!((built, budget.used()), ((Some(caps), 1), 1_000));
    let one_nonce = Stand {
        one_nonce: true,
        ..wide
    };
    let built = build(&two, &apart, one_nonce);
    assert_eq!(built, (Some(DriverError::Nonce), 2));

    let boxed = |boxes| ClientConfig {
        fetch: FetchConfig {
            boxes,
            ..client_config(0).fetch
        },
        ..client_config(0)
    };
    let shared = |reserve| Stand {
        buffers: 32,
        reserve,
        ring: 16,
        ..STAND
    };
    let four = [boxed(4); 2];
    assert_eq!(build(&four, &apart, shared(24)), (None, 2));
    // The pool's refusal carries the reserve and the ring the client's bound read: the stand's reserve, one below the ring of 16 plus the batch.
    let (refused, built) = build(&four, &apart, shared(23));
    let short = matches!(
        refused,
        Some(DriverError::Client(ClientError::Pool {
            reserve: 23,
            ring: 16,
            ..
        }))
    );
    assert!(short && built == 0, "{refused:?}, {built} built");
    let built = build(&[boxed(5), boxed(4)], &apart, shared(24));
    assert_eq!(
        built,
        (Some(DriverError::Boxes), 0),
        "boxes that together pass the data capacity"
    );
}

#[test]
fn a_driver_for_several_owners_refuses_each_row_of_its_build_and_charges_nothing() {
    the_build_of_a_driver_for_several_owners();
}

/// The stand and the slots of the two cases on a refused build's route table: a pool for two clients, a table of the four routes that two slots of one endpoint each ask, and the slots of shards 7 and 9.
fn a_table_of_four_for_two_slots() -> (Stand, [Slot<'static>; 2]) {
    let stand = Stand {
        buffers: 65 + 48,
        routes: 4,
        ..STAND
    };
    let slot = |number, endpoints| Slot {
        shard: shard(number),
        endpoints,
    };
    (stand, [slot(7, &[0]), slot(9, &[1])])
}

/// A build refused at its claim leaves the route table as it was. Three other shards hold a route in a table of four ahead of the build, so one place is vacant and the two declared shards have none. The build is refused as `Routes` behind both clients' nonces, and the table reads three places and no refused frame, as ahead of the build. A claim that held one shard at a time would give shard 7 the last place before it refused shard 9, and the table would read four places.
#[test]
fn a_build_refused_at_its_claim_leaves_the_route_table_as_it_was() {
    let (stand, slots) = a_table_of_four_for_two_slots();
    let config = DriverConfig {
        clients: &[client_config(0); 2],
        slots: &slots,
        key_function: key_number,
        ..config()
    };
    let stand = Stand { taken: 3, ..stand };
    let (refused, drawn, [ahead, behind]) =
        refusal_and_table(config, &mut EngineBudget::new(1 << 24), stand);
    assert_eq!((refused, drawn), (Some(DriverError::Routes), 2));
    assert_eq!(
        ahead,
        (3, 0),
        "premise: three places taken ahead of the build"
    );
    assert_eq!(
        behind, ahead,
        "a build refused at its claim held a place of the table"
    );
}

/// A build that a client's own check or the nonce fill refuses leaves the route table as it was, since the claim is the build's last refusal. Over a table of four with no place taken, a build whose second client's window cap is zero is refused by that client's own check, and a build whose fill hands both clients one nonce is refused as `Nonce`: behind each the table holds no place. A claim ahead of the first client would leave the two declared shards' places held behind each refusal.
#[test]
fn a_build_refused_by_a_client_or_by_the_nonce_leaves_the_route_table_as_it_was() {
    let (stand, slots) = a_table_of_four_for_two_slots();
    let two = [client_config(0); 2];
    let mut narrow = two;
    narrow[1].caps.window = 0;
    let one_nonce = Stand {
        one_nonce: true,
        ..stand
    };
    let caps = DriverError::Client(ClientError::Caps);
    let rows = [(narrow, stand, caps), (two, one_nonce, DriverError::Nonce)];
    let tables = rows.map(|(clients, stand, refusal)| {
        let config = DriverConfig {
            clients: &clients,
            slots: &slots,
            key_function: key_number,
            ..config()
        };
        let (refused, _, table) = refusal_and_table(config, &mut EngineBudget::new(1 << 24), stand);
        assert_eq!(refused, Some(refusal));
        table
    });
    assert_eq!(
        tables,
        [[(0, 0); 2]; 2],
        "the table ahead of each build and behind it, for the client's refusal and for the nonce's"
    );
}

/// The control: a build that holds each client's boxes to the data capacity alone, with no sum over the clients, takes the two clients whose boxes each fit and together pass it.
#[test]
#[should_panic(expected = "boxes that together pass the data capacity")]
fn negative_control_a_build_that_sums_no_boxes_takes_clients_whose_boxes_together_pass_the_cap() {
    let _planted = plant(Plant::BoxesUnsummed);
    the_build_of_a_driver_for_several_owners();
}

/// The slot counts of the stored vector.
const COUNTS: [u32; 6] = [1, 2, 3, 4, 7, 8];

/// The stored vector of the key function: a key's first byte and its slot under each of [`COUNTS`]. Each slot was computed apart from the function, by shell arithmetic as `((first - 100 + 256) % 256) % count`, for ten first bytes on both sides of the base and at both ends of a byte.
const STORED: [(u8, [u32; 6]); 10] = [
    (0, [0, 0, 0, 0, 2, 4]),
    (1, [0, 1, 1, 1, 3, 5]),
    (99, [0, 1, 0, 3, 3, 7]),
    (100, [0, 0, 0, 0, 0, 0]),
    (101, [0, 1, 1, 1, 1, 1]),
    (103, [0, 1, 0, 3, 3, 3]),
    (163, [0, 1, 0, 3, 0, 7]),
    (199, [0, 1, 0, 3, 1, 3]),
    (200, [0, 0, 1, 0, 2, 4]),
    (255, [0, 1, 2, 3, 1, 3]),
];

/// The key function gives each stored key and slot count its stored slot. A key of the vector holds its first byte, thirty bytes of `0xEE` and a last byte of seven times the first, so a function that read any byte but the first would leave the vector. For every key the cluster profiles' fixture builds, key number `k` as the key of first byte `100 + k`, the slot is `k` modulo the count, which is the profiles' declared contract; and with no slot the function names none.
fn the_key_function_over_its_vector() {
    for (first, slots) in STORED {
        let mut stored = [0xEE; 32];
        (stored[0], stored[31]) = (first, first.wrapping_mul(7));
        for (count, slot) in COUNTS.into_iter().zip(slots) {
            assert_eq!(
                key_number(&stored, count),
                slot,
                "the key of first byte {first} under {count} slots left the stored vector"
            );
        }
    }
    for number in 0..=155u8 {
        for count in 1..=8 {
            let built = key(KEY_NUMBER_BASE + number);
            assert_eq!(key_number(&built, count), u32::from(number) % count);
        }
    }
    assert_eq!(key_number(&key(101), 0), 0);
}

#[test]
fn the_key_function_gives_each_stored_key_and_slot_count_its_stored_slot() {
    the_key_function_over_its_vector();
}

/// The control: a key function that reads the key from its other end, its last byte in place of its first, leaves the stored vector.
#[test]
#[should_panic(expected = "left the stored vector")]
fn negative_control_a_key_function_of_a_changed_byte_order_leaves_the_stored_vector() {
    let _planted = plant(Plant::KeyReadBackwards);
    the_key_function_over_its_vector();
}

/// The production key function's base is the base the cluster profiles' fixture adds to a key's number, so a change of either fails here.
#[test]
fn the_key_functions_base_is_the_cluster_profiles_base() {
    assert_eq!(KEY_NUMBER_BASE, crate::net::world_tests::cluster::KEY_BASE);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Former {
    Gone,
    RetainedVolume,
    RetiredVolume,
}

const HOSTED: SessionPolicy = SessionPolicy {
    silence_floor_us: crate::native::hosted::SILENCE_FLOOR_US,
    ..POLICY
};

fn a_handoff_to_the_standby_s_host(former: Former, asks: bool) -> (u64, u64, u64) {
    let _planted = (!asks).then(|| plant(Plant::NoQuestion));
    let mut read = None;
    let slots = &a_pair_and_one()[..1];
    owners_with(HOSTED, &[], ENTRIES, 0x7A51, slots, (2, 2), |mut scene| {
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.until(400, "the owner serves", |scene| scene.serves(0));
        let now = scene.now();
        install_view_of(scene.cells[0].owner.as_mut().expect("the owner"), now);
        let stored = scene.put(key(100), 1, b"ahead of the handoff");
        assert_eq!(
            (stored.outcome, stored.endpoint),
            (Outcome::Published, Some(0))
        );
        scene.until(8_000, "the standby's third opening fails", |scene| {
            scene.driver.record_of(1).failed >= 3 && down(scene, 1).is_some()
        });
        scene.launch(1, (SHARDS[0], 2, 0));
        let now = scene.now();
        let cell = &mut scene.cells[0];
        match former {
            Former::Gone => {
                cell.coverage = None;
                drop((cell.owner.take(), cell.control.take()));
            }
            Former::RetainedVolume => {
                install_deposed_view_of(cell.owner.as_mut().expect("the owner"), now);
            }
            Former::RetiredVolume => {
                install_retired_view_of(cell.owner.as_mut().expect("the owner"), now);
            }
        }
        let (handed, asked) = (scene.turn, scene.driver.questions());
        let mut first_ended = None;
        while scene.turn < handed + 30_000 {
            let id = scene.submit(key(100), Request::Get, &[], 2_000_000);
            let ended = scene.end(id, 21_000);
            first_ended.get_or_insert(scene.turn - 1 - handed);
            if ended.endpoint == Some(1) {
                read = Some((
                    first_ended.unwrap_or_default(),
                    scene.turn - 1 - handed,
                    scene.driver.questions() - asked,
                ));
                return;
            }
        }
    });
    read.expect("the standby answers a get within 30,000 rounds")
}

#[test]
fn a_handoff_to_a_standby_s_host_is_learned_at_the_standby_s_next_opening_and_sooner_only_from_a_retired_volume_s_holder()
 {
    let formers = [Former::Gone, Former::RetainedVolume, Former::RetiredVolume];
    let measured = formers
        .map(|former| [false, true].map(|asks| a_handoff_to_the_standby_s_host(former, asks)));
    assert_eq!(
        measured,
        [
            [(1003, 1006, 0), (1003, 1006, 4)],
            [(1003, 1006, 0), (1003, 1006, 4)],
            [(1003, 1006, 0), (91, 346, 1)],
        ],
        "rounds from the handoff to the end of the get out at it and to the standby's first answer, and the questions sent, with the question off and with it, where the former owner is gone, answers over a volume its successor kept, and answers over a retired volume"
    );
}

/// `holders_toward` reads the volume state and tenure from each decodable HOLDER queued toward the driver on `endpoint`'s link.
fn holders_toward(
    scene: &Owners<'_>,
    endpoint: usize,
) -> Vec<(Option<VolumeState>, Option<Tenure>)> {
    let mut found = Vec::new();
    scene.cells[endpoint].net.borrow_mut().retain(0, |bytes| {
        let header = Message::decode(0, 0, 0, bytes).header;
        if header.is_some_and(|header| header.kind == Kind::Holder)
            && let Ok(body) = OwnershipBody::decode(Kind::Holder, &bytes[HEADER_LEN..])
        {
            found.push((body.volume.map(|volume| volume.state), body.tenure));
        }
        true
    });
    found
}

/// The successor's READY binds the route before the former owner answers the GET's question. When `one_id` is true, the successor uses the former owner's attachment; otherwise it uses its own.
fn a_retired_former_owner_answers_behind_its_successor_s_ready(
    one_id: bool,
) -> (Option<HighWater>, Tenure, Outcome, Option<u32>) {
    let mut read = None;
    let slots = &a_pair_and_one()[..1];
    owners_with(HOSTED, &[], ENTRIES, 0x1E00, slots, (2, 2), |mut scene| {
        let (former, successor) = ((SHARDS[0], 1, 0), (SHARDS[0], 2, 0));
        scene.launch(0, former);
        scene.until(400, "the owner serves", |scene| scene.serves(0));
        let now = scene.now();
        install_view_of(scene.cells[0].owner.as_mut().expect("the owner"), now);
        let stored = scene.put(key(100), 1, b"ahead of the flip");
        assert_eq!(
            (stored.outcome, stored.endpoint),
            (Outcome::Published, Some(0))
        );
        let now = scene.now();
        install_flipped_view_of(scene.cells[0].owner.as_mut().expect("the owner"), now);
        let asked = scene.driver.questions();
        let waits = scene.submit(key(100), Request::Get, &[], 400_000);
        scene.round();
        scene.cells[0].silent = true;
        scene.until(200, "the get's first question leaves", |scene| {
            scene.driver.questions() == asked + 1
        });
        let pair = match one_id {
            true => attachment(0, former),
            false => attachment(1, successor),
        };
        scene.launch_as(1, successor, pair);
        scene.until(1_100, "the successor serves", |scene| scene.serves(1));
        let active = scene.rows()[1].session.active;
        let tenure = active.expect("the successor's session").tenure;
        assert_eq!(
            scene.routes.route(shard(SHARDS[0])),
            Some(HighWater::Bound(tenure)),
            "premise: the successor's READY binds the route ahead of the former owner's answer"
        );
        let ended = scene.end(waits, 20);
        assert_eq!(
            (ended.outcome, ended.status),
            (Outcome::Failed, Some(Status::SessionMismatch)),
            "premise: the route's rise ends the get that waited at the former owner"
        );
        scene.cells[0].silent = false;
        let mut holders = Vec::new();
        for _ in 0..40 {
            scene.round();
            holders.extend(holders_toward(&scene, 0));
        }
        let retired = (Some(VolumeState::Retired), None);
        assert!(
            !holders.is_empty() && holders.iter().all(|holder| *holder == retired),
            "premise: the former owner's HOLDER names its volume retired and no tenure: {holders:?}"
        );
        let route = scene.routes.route(shard(SHARDS[0]));
        let next = scene.submit(key(100), Request::Get, &[], 20_000);
        let next = scene.end(next, 400);
        read = Some((route, tenure, next.outcome, next.endpoint));
    });
    read.expect("the scene ran")
}

#[test]
fn a_retired_former_owner_s_late_holder_leaves_its_successor_s_generation_bound() {
    let (route, tenure, outcome, endpoint) =
        a_retired_former_owner_answers_behind_its_successor_s_ready(false);
    assert_eq!(
        (route, outcome, endpoint),
        (Some(HighWater::Bound(tenure)), Outcome::Missing, Some(1)),
        "with a host ID for each attachment the route stays bound to the successor, whose volume holds no object of the key"
    );
}

#[test]
fn negative_control_one_host_id_for_two_attachments_lets_a_retired_former_owner_darken_its_successor()
 {
    let (route, tenure, outcome, endpoint) =
        a_retired_former_owner_answers_behind_its_successor_s_ready(true);
    let dark = HighWater::Dark {
        generation: tenure.generation,
        epoch: tenure.epoch,
    };
    assert_eq!(
        (route, outcome, endpoint),
        (Some(dark), Outcome::OwnerUnavailable, None),
        "with the former owner's host ID in the successor's token the late HOLDER darkens the successor's generation"
    );
}

/// The route of slot 0's shard, and the outcome and endpoint of one get of the slot.
type Reading = (Option<HighWater>, Outcome, Option<u32>);

/// The tuple contains the route after the former owner's HOLDER, the tenure that HOLDER names, and one [`Reading`] per relaunch at the same address, in `later` order.
fn a_former_owner_names_its_host_s_later_pair(
    later: &[Tenured],
) -> (Option<HighWater>, Tenure, Vec<Reading>) {
    let mut read = None;
    let homes = 1 + later.len();
    let slots = &one_slot(&[0]);
    owners_with(
        HOSTED,
        &[],
        ENTRIES,
        0x1E01,
        slots,
        (1, homes),
        |mut scene| {
            let former = (SHARDS[0], 1, 0);
            scene.launch(0, former);
            scene.until(400, "the owner serves", |scene| scene.serves(0));
            let active = scene.rows()[0].session.active;
            let held = active.expect("the owner's session").tenure;
            let now = scene.now();
            install_view_of(scene.cells[0].owner.as_mut().expect("the owner"), now);
            let stored = scene.put(key(100), 1, b"ahead of the transfer");
            assert_eq!(
                (stored.outcome, stored.endpoint),
                (Outcome::Published, Some(0))
            );
            let now = scene.now();
            install_returned_view_of(scene.cells[0].owner.as_mut().expect("the owner"), now);
            let waits = scene.submit(key(100), Request::Get, &[], 400_000);
            let (mut holders, mut ended) = (Vec::new(), None);
            for _ in 0..200 {
                scene.round();
                holders.extend(holders_toward(&scene, 0));
                if let Taken::Done(terminal) = scene.driver.take(waits) {
                    ended = Some((terminal.outcome, terminal.status));
                    break;
                }
            }
            let named = Tenure {
                epoch: ActivatedEpoch::new(held.epoch.get() + 4).expect("an epoch"),
                ..held
            };
            assert_eq!(
                holders,
                [(Some(VolumeState::Active), Some(named))],
                "premise: the former owner's one HOLDER names its volume active and the record's pair, two attempts above its own, under its own host ID"
            );
            assert_eq!(
                ended,
                Some((Outcome::Failed, Some(Status::SessionMismatch))),
                "premise: the route's rise ends the get that waited at the former owner"
            );
            let candidate = scene.routes.route(shard(SHARDS[0]));
            let other = attachment(1, former);
            let mut readings = Vec::new();
            for &tenured in later {
                let cell = &mut scene.cells[0];
                cell.coverage = None;
                drop((cell.owner.take(), cell.control.take()));
                scene.launch_as(0, tenured, other);
                for _ in 0..1_300 {
                    scene.round();
                }
                let next = scene.submit(key(100), Request::Get, &[], 20_000);
                let next = scene.end(next, 400);
                let route = scene.routes.route(shard(SHARDS[0]));
                readings.push((route, next.outcome, next.endpoint));
            }
            read = Some((candidate, named, readings));
        },
    );
    read.expect("the scene ran")
}

#[test]
fn a_former_owner_that_names_its_host_s_later_pair_leaves_the_restart_s_bump_bound_under_another_host_id()
 {
    let bump = (SHARDS[0], 1, 3);
    let (candidate, named, readings) = a_former_owner_names_its_host_s_later_pair(&[bump]);
    let bound = Tenure {
        epoch: ActivatedEpoch::new(named.epoch.get() + 2).expect("an epoch"),
        host: attachment(1, bump).exhid,
        ..named
    };
    assert_eq!(
        (candidate, readings),
        (
            Some(HighWater::Candidate(named)),
            vec![(Some(HighWater::Bound(bound)), Outcome::Missing, Some(0))]
        ),
        "the route is a Candidate of the pair the former owner named, and the READY of the pair one attempt above it binds under another host ID"
    );
}

#[test]
fn negative_control_the_pair_a_former_owner_named_reads_conflict_under_another_host_id_until_the_next_pair()
 {
    let (same, bump) = ((SHARDS[0], 1, 2), (SHARDS[0], 1, 3));
    let (candidate, named, readings) = a_former_owner_names_its_host_s_later_pair(&[same, bump]);
    let conflict = HighWater::Conflict {
        generation: named.generation,
        epoch: named.epoch,
    };
    let bound = Tenure {
        epoch: ActivatedEpoch::new(named.epoch.get() + 2).expect("an epoch"),
        host: attachment(1, bump).exhid,
        ..named
    };
    assert_eq!(
        (candidate, readings),
        (
            Some(HighWater::Candidate(named)),
            vec![
                (Some(conflict), Outcome::OwnerUnavailable, None),
                (Some(HighWater::Bound(bound)), Outcome::Missing, Some(0))
            ]
        ),
        "an owner of the named pair under another host ID is refused, and the next pair's READY binds"
    );
}
