//! The service's own store goes back in time while the owner serves on: a restore, a failover to a copy that lags,
//! a change taken back by hand.
//!
//! [`Zone`] turns two request drivers, each on a link of its own under a principal of its own, beside one owner that
//! holds the request counts of the start plan for two clients. The store is the case's own: a row with a value and
//! a version. A value is told by the history that committed it and by its version there, and an object's bytes name
//! both, so a get tells which value it read whatever version the put named.

use std::cell::RefCell;
use std::rc::Rc;

use crate::net::OwnerConfig;
use crate::net::client::ClientConfig;
use crate::net::driver::{
    Driver, DriverConfig, DriverMemory, OperationId, Outcome, PeerMemory, Request, Submit, Taken,
    Terminal,
};
use crate::net::fetch::Releases;
use crate::net::frame::{Kind, Status};
use crate::net::link::{LinkEnd, Net, network};
use crate::net::memory::{EndpointConfig, sources};
use crate::net::owner_tests::{OWNER, PRINCIPALS, TestOwner, client_config, entries};
use crate::net::packet::{PacketPool, test_arena};
use crate::net::rules::Message;
use crate::net::session::Caps;
use crate::storage::owner_fixture::{
    Shape, SimControl, TestPlatform, arena, sequence_storage_for_puts, set_clock,
};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::Client as StoreClient;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::{BufferArena, CacheVersion, EngineBudget, PoolKind, Storage};

#[path = "outside_store_costs.rs"]
mod costs;
#[path = "outside_store_model.rs"]
mod model;
#[path = "outside_store_sets.rs"]
mod sets;
#[path = "outside_store_times.rs"]
mod times;
#[path = "outside_store_walks.rs"]
mod walks;

use super::super::questions::SHIPPED;
use super::super::{LIMITS, ONE_SLOT, ROUND_US, SHAPE, fenced, fixed, slot_zero};

/// The request counts of the start plan on `ebs` for two clients: 8 gets and 4 puts, half of each for one client.
const PLANNED: OwnerConfig = OwnerConfig {
    caps: Caps {
        slots: 6,
        window: 16,
    },
    serve: crate::net::ServeConfig {
        slots: 6,
        replies: 12,
        ..OWNER.serve
    },
    request_slots: 12,
    peer_requests: 6,
    peer_put_reserve: 2,
    put: crate::net::PutConfig {
        puts: 4,
        peer_puts: 2,
        run_waiters: 4,
        window: 16,
        run_wait_us: 60_000,
        ..OWNER.put
    },
    follow: crate::net::FollowConfig {
        followers: 8,
        fill_followers: 2,
        peer_followers: 4,
        ..OWNER.follow
    },
    ..OWNER
};

/// What a host's client process is built over.
struct Home<'m> {
    endpoint: EndpointConfig,
    packets: &'m BufferArena<TestPlatform>,
    receive: &'m PacketPool<'m>,
    sourcing: &'m BufferArena<TestPlatform>,
    releases: &'m Releases,
}

/// One host of the service and its client process.
struct Host<'m> {
    driver: Option<Driver<'m, LinkEnd<'m>>>,
    net: Rc<RefCell<Net<'m>>>,
    address: LinkEnd<'m>,
    home: Home<'m>,
    /// The frames that `gate` took off the way to the owner.
    kept: Vec<Vec<u8>>,
    gate: &'static [Kind],
}

struct Zone<'s, 'm> {
    hosts: [Host<'m>; 2],
    owner: TestOwner<'s, 'm, 'm>,
    control: SimControl,
    coverage: StoreClient<Shared, MemLog>,
    turn: u64,
    storage: &'s Storage<TestPlatform>,
    /// How far the storage's clock runs ahead of the links'.
    ahead_ns: u64,
    /// The owner writes no coverage page of itself.
    pages_held: bool,
    entries: u32,
    /// The life of each put.
    life_ms: u32,
}

/// The deadline of a request that no case ends by its deadline.
const LONG_US: u64 = 60_000_000;

/// One fragment's object, which names its value and nothing else.
const LEN: usize = 4_000;

/// A value: the history that committed it in the high half, and its version there in the low one.
type Value = u64;

fn value(history: u64, version: u64) -> Value {
    history << 32 | version
}

fn object(value: Value) -> Vec<u8> {
    let mut bytes = vec![value as u8; LEN];
    bytes[..8].copy_from_slice(&value.to_le_bytes());
    bytes
}

/// The key of a name, spread over the coverage's pages as a digest is.
fn name_key(name: u32) -> [u8; 32] {
    let mut key = [0x5A; 32];
    let spread = SplitMix64::new(name.into()).next_u64();
    key[..8].copy_from_slice(&spread.to_le_bytes());
    key[8..12].copy_from_slice(&name.to_le_bytes());
    key
}

/// What a request answered: the value that a get's bytes name, or its outcome and status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Value(Value),
    Miss,
    Done,
    Ended(Outcome, Option<Status>),
}

fn answer(terminal: &Terminal) -> Answer {
    match terminal.outcome {
        Outcome::Complete => {
            let bytes = terminal.bytes();
            let value = u64::from_le_bytes(bytes[..8].try_into().expect("a value"));
            assert!(
                bytes[8..].iter().all(|byte| *byte == value as u8),
                "the object is whole"
            );
            Answer::Value(value)
        }
        Outcome::Missing => Answer::Miss,
        Outcome::Published | Outcome::Acknowledged => Answer::Done,
        other => Answer::Ended(other, terminal.status),
    }
}

/// What a case sizes: the volume, the coverage's pages and the entries of each process's table.
#[derive(Debug, Clone, Copy)]
struct Size {
    shape: Shape,
    pages: u16,
    page_cap: u32,
    entries: u32,
}

const SMALL: Size = Size {
    shape: Shape {
        units: 960,
        slots: 32,
    },
    pages: 64,
    page_cap: 4096,
    entries: 16,
};

fn zone(seed: u64, body: impl FnOnce(&mut Zone<'_, '_>)) {
    zone_of(SMALL, seed, body);
}

/// Runs `body` over a zone of seed `seed` whose two processes hold a session each.
fn zone_of(size: Size, seed: u64, body: impl FnOnce(&mut Zone<'_, '_>)) {
    let _sessions = crate::storage::restart_sessions();
    crate::storage::store_tests::PAGES.set(size.pages);
    crate::storage::store_tests::PAGE_CAP.set(size.page_cap);
    let puts = PLANNED.put.puts;
    let reads = PLANNED.request_slots - puts;
    let mut storage = sequence_storage_for_puts(
        LIMITS.body_cap as usize,
        size.shape,
        (reads, puts, puts as usize),
    );
    storage.install_hasher(crate::index::KeyHasher::with_key_pair(
        seed,
        seed.rotate_left(32),
    ));
    let buffers = crate::storage::volume_fixture::arena_with(
        crate::net::BUFFERS_PER_READ * reads,
        2 * storage.fill_capacity() as u32,
    );
    let controls = crate::net::put_tests::Controls::default();
    let owner_packets = test_arena(8 + puts * PLANNED.put.window, 16_384);
    let owner_receive = PacketPool::new(&owner_packets, PoolKind::PacketReceive, 8).unwrap();
    let boxes = 4 * PLANNED.caps.window;
    let count = 2;
    let packets: Vec<_> = (0..count)
        .map(|_| test_arena(SHAPE.batch + boxes, 16_384))
        .collect();
    let sourcing: Vec<_> = (0..count).map(|_| arena(16)).collect();
    let mut budget = EngineBudget::new(1 << 28);
    let boards: Vec<_> = (0..count)
        .map(|_| Releases::new(PLANNED.caps.slots, &mut budget).unwrap())
        .collect();
    let pools: Vec<_> = (packets.iter())
        .map(|packets| {
            PacketPool::new(packets, PoolKind::PacketReceive, SHAPE.receive_reserve).unwrap()
        })
        .collect();
    let endpoint = EndpointConfig {
        request_slots: PLANNED.caps.slots,
        peer_requests: PLANNED.caps.slots,
        ..SHAPE
    };
    let mut ends = Vec::new();
    let hosts = [0, 1].map(|host: usize| {
        let (near, far, net) = network(256, 8384, seed + host as u64, Default::default());
        ends.push(far);
        Host {
            driver: None,
            net,
            address: near,
            home: Home {
                endpoint,
                packets: &packets[host],
                receive: &pools[host],
                sourcing: &sourcing[host],
                releases: &boards[host],
            },
            kept: Vec::new(),
            gate: &[],
        }
    });
    let device = controls.scope(&buffers).device(&storage);
    let (mut owner, control) = crate::net::put_tests::start_on(
        device,
        &storage,
        &owner_receive,
        ends,
        (PLANNED, &PRINCIPALS),
        crate::entropy::fixed_draws([0xA0; 16]),
    )
    .map_err(|(refused, _)| refused)
    .expect("the owner starts");
    let coverage = fenced(&mut owner);
    let mut zone = Zone {
        hosts,
        owner,
        control,
        coverage,
        turn: 0,
        storage: &storage,
        ahead_ns: 0,
        pages_held: false,
        entries: size.entries,
        life_ms: 7_200_000,
    };
    zone.start(0);
    zone.start(1);
    for _ in 0..1_000 {
        if zone.ready(0) && zone.ready(1) {
            return body(&mut zone);
        }
        zone.round();
    }
    panic!("both sessions stand")
}

impl Zone<'_, '_> {
    fn now(&self) -> u64 {
        self.turn * ROUND_US
    }

    fn start(&mut self, host: usize) {
        let at = &mut self.hosts[host];
        let home = &at.home;
        let mut budget = EngineBudget::new(1 << 26);
        let base = client_config(host);
        let client = ClientConfig {
            caps: PLANNED.caps,
            fetch: crate::net::FetchConfig {
                window: PLANNED.caps.window,
                boxes: 4 * PLANNED.caps.window,
                ..base.fetch
            },
            upload: crate::net::UploadConfig {
                attempts: 100_000,
                ..base.upload
            },
            ..base
        };
        let config = DriverConfig {
            clients: &[client],
            entries: self.entries,
            limits: LIMITS,
            slots: &ONE_SLOT[..],
            key_function: slot_zero,
            policy: SHIPPED.policy,
        };
        let memory = DriverMemory {
            receive: home.receive,
            endpoint: home.endpoint.validate(home.packets.config()).unwrap(),
            peers: vec![PeerMemory {
                releases: home.releases,
                sources: sources(home.sourcing, 16, &mut budget).unwrap(),
            }],
            routes: crate::net::client_tests::routes(),
        };
        let keys = &entries()[host..=host];
        let nonce = fixed(0x40 * (host as u8 + 1));
        let end = at.address.rejoin();
        let driver = Driver::new(config, memory, end, keys, 1, &mut budget, nonce);
        at.driver = Some(driver.expect("the driver builds"));
    }

    fn ready(&self, host: usize) -> bool {
        (self.hosts[host].driver.as_ref()).is_some_and(|driver| driver.session_generation(0) > 0)
    }

    /// One turn of the links, of each process, of the device and of the owner with its page writes.
    fn round(&mut self) {
        let (turn, now) = (self.turn, self.now());
        for host in &mut self.hosts {
            host.net.borrow_mut().advance(turn);
            host.driver.as_mut().expect("a process").turn(now);
            let (gate, kept) = (host.gate, &mut host.kept);
            host.net.borrow_mut().retain(1, |bytes| {
                let taken = kind_of(bytes).is_some_and(|kind| gate.contains(&kind));
                if taken {
                    kept.push(bytes.to_vec());
                }
                !taken
            });
        }
        set_clock(
            self.storage,
            &[Some((now + 1_000_000) * 1_000 + self.ahead_ns)],
        );
        for command in self.control.held() {
            if !command.posted {
                self.control.release(command.token);
            }
        }
        self.control.tick(64);
        self.owner.poll(now);
        if !self.pages_held {
            let covered = (self.owner).cover_pending(&mut self.coverage, &mut Vec::new(), now);
            assert!(covered.is_ok(), "the owner keeps its fencing");
        }
        self.turn += 1;
    }

    fn rounds(&mut self, rounds: u64) {
        for _ in 0..rounds {
            self.round();
        }
    }

    fn submit(&mut self, host: usize, name: u32, request: Request, bytes: &[u8]) -> OperationId {
        let len = match request {
            Request::Get => (LIMITS.metadata_cap + LIMITS.body_cap) as usize,
            _ => bytes.len(),
        };
        let mut buffer = vec![0; len];
        buffer[..bytes.len()].copy_from_slice(bytes);
        let now = self.now();
        let submit = Submit {
            key: name_key(name),
            request,
            intended_us: now,
            attempted_us: now,
            deadline_us: now + LONG_US,
            buffer: buffer.into(),
        };
        let driver = self.hosts[host].driver.as_mut().expect("a process");
        match driver.submit(submit, now) {
            Ok(id) => id,
            Err(_) => panic!("an entry is free"),
        }
    }

    fn put(&mut self, host: usize, name: u32, version: u64, value: Value) -> OperationId {
        let request = Request::Put {
            version: CacheVersion(version),
            metadata_len: 0,
            body_len: LEN as u32,
            ttl_ms: self.life_ms,
        };
        self.submit(host, name, request, &object(value))
    }

    fn take(&mut self, host: usize, id: OperationId) -> Option<Answer> {
        match self.hosts[host]
            .driver
            .as_mut()
            .expect("a process")
            .take(id)
        {
            Taken::Done(terminal) => Some(answer(&terminal)),
            _ => None,
        }
    }

    /// Rounds until the request ends, and what it answered.
    fn end(&mut self, host: usize, id: OperationId) -> Answer {
        for _ in 0..1_000_000 {
            if let Some(answer) = self.take(host, id) {
                return answer;
            }
            self.round();
        }
        panic!("the request ends")
    }

    fn get(&mut self, host: usize, name: u32) -> Answer {
        let id = self.submit(host, name, Request::Get, &[]);
        self.end(host, id)
    }

    /// Fills `name` with the store's row, and what the put answered.
    fn fill(&mut self, host: usize, name: u32, version: u64, value: Value) -> Answer {
        let id = self.put(host, name, version, value);
        self.end(host, id)
    }

    /// An invalidate of 1 through `high`, held to its receipt.
    fn purge(&mut self, host: usize, name: u32, high: u64) {
        let id = self.submit(host, name, Request::Invalidate { low: 1, high }, &[]);
        assert_eq!(
            self.end(host, id),
            Answer::Done,
            "the purge is acknowledged"
        );
    }

    /// Sends a put of `row`, a version and a value, whose frames of `kind` stay on the way until [`Zone::land`].
    fn hold(&mut self, host: usize, name: u32, row: (u64, Value), kind: Kind) -> OperationId {
        self.hosts[host].gate = match kind {
            Kind::PutData => &[Kind::PutData],
            _ => &[Kind::PutBegin],
        };
        let id = self.put(host, name, row.0, row.1);
        for _ in 0..1_000 {
            if (self.hosts[host].kept.iter()).any(|frame| kind_of(frame) == Some(kind)) {
                return id;
            }
            self.round();
        }
        panic!("the frame leaves")
    }

    fn land(&mut self, host: usize, id: OperationId) -> Answer {
        let at = &mut self.hosts[host];
        at.gate = &[];
        for frame in at.kept.drain(..) {
            at.net.borrow_mut().inject(1, &frame);
        }
        self.end(host, id)
    }
}

fn kind_of(frame: &[u8]) -> Option<Kind> {
    (Message::decode(0, 1, 0, frame).header).map(|header| header.kind)
}

const KEY: u32 = 1;

/// The service's store for one object, and its saves by "Commit, then purge" of `docs/agents/hosted-client.md`.
struct Store {
    history: u64,
    version: u64,
    value: Value,
}

impl Store {
    /// The object made, saved up to version `n` and filled by process 0 behind each save, with the store then put
    /// back to its copy of version `m`.
    fn went_back(zone: &mut Zone<'_, '_>, n: u64, m: u64) -> Self {
        let mut store = Self {
            history: 0,
            version: 0,
            value: 0,
        };
        for _ in 0..n {
            store.save(zone, 0);
            let filled = zone.fill(0, KEY, store.version, store.value);
            assert_eq!(filled, Answer::Done, "a fill of the store's own version");
        }
        Self {
            history: 1,
            version: m,
            value: value(0, m),
        }
    }

    fn save(&mut self, zone: &mut Zone<'_, '_>, host: usize) {
        self.version += 1;
        self.value = value(self.history, self.version);
        if self.version > 1 {
            zone.purge(host, KEY, self.version - 1);
        }
    }
}

/// The store went from version 5 back to version 2, and the service saves three times behind it. Each save reads
/// `Acknowledged` for its purge, and the last one makes version 5 again.
#[test]
fn outside_a_version_that_the_store_gives_out_again_answers_no_value_of_the_history_it_left() {
    zone(0x0C01, |zone| {
        let mut store = Store::went_back(zone, 5, 2);
        for _ in 0..3 {
            store.save(zone, 1);
        }
        assert_eq!((store.version, store.value), (5, value(1, 5)));
        assert_ne!(
            zone.get(1, KEY),
            Answer::Value(value(0, 5)),
            "the store holds another value at version 5, and three saves were purged with an answer"
        );
    });
}

/// "Status 3 on every fill of a key" of `docs/agents/hosted-client.md`: a put above every purged version, with bytes
/// of a newer snapshot, ends the refusals. A put of the lost history stood on the way across the moment.
#[test]
fn outside_a_put_above_every_purged_version_is_what_the_key_answers_from_then_on() {
    zone(0x0C02, |zone| {
        let store = Store::went_back(zone, 4, 2);
        // Ahead of the moment version 5 was committed and 1 through 4 purged. Process 0 missed, and read version 5.
        zone.purge(0, KEY, 4);
        let late = zone.hold(0, KEY, (5, value(0, 5)), Kind::PutBegin);
        let refused = Answer::Ended(Outcome::Failed, Some(Status::Contended));
        assert_eq!(zone.get(1, KEY), Answer::Miss);
        assert_eq!(zone.fill(1, KEY, store.version, store.value), refused);
        // The highest purged version is 4, so the service gives its row the version 5.
        assert_eq!(zone.fill(1, KEY, 5, value(1, 5)), Answer::Done);
        assert_eq!(zone.get(1, KEY), Answer::Value(value(1, 5)));
        assert_eq!(zone.land(0, late), Answer::Done);
        assert_eq!(
            zone.get(1, KEY),
            Answer::Value(value(1, 5)),
            "the put that the guide names is behind every purge"
        );
    });
}

/// "A key for each value" of the same guide, with the name formed over the object and the value's version.
#[test]
fn outside_a_name_of_a_version_that_comes_again_answers_no_value_of_the_history_that_the_store_left()
 {
    zone(0x0C03, |zone| {
        for version in 1..=5 {
            let filled = zone.fill(0, version, 1, value(0, version.into()));
            assert_eq!(filled, Answer::Done);
        }
        // The store is back at version 2, the next save makes version 3 anew, and nobody has filled it.
        assert_eq!(zone.get(1, 3), Answer::Miss);
    });
}
