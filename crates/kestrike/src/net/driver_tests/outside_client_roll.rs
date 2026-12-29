//! A service ships a new build of itself: a client process ends and the next one starts under the same principal,
//! while the owner serves on and a second process of the service goes on beside it.
//!
//! [`Zone`] turns two request drivers, each on a link of its own under a principal of its own, beside one owner that
//! holds the request counts of the start plan for two clients. A process ends in order, by the driver's close, or
//! silent, by a drop that sends no frame. What it had on the way to the owner is delivered in time, behind the next
//! process's READY, or never. The next process is a new driver under a boot nonce of its own at the same address.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use crate::net::OwnerConfig;
use crate::net::client::ClientConfig;
use crate::net::datagram::PeerId;
use crate::net::driver::{
    Driver, DriverConfig, DriverMemory, Limits, OperationId, Outcome, PeerMemory, Request, Submit,
    Taken, Terminal,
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
    Shape, SimControl, TestPlatform, arena, sequence_storage_for_puts,
};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::Client as StoreClient;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::{BufferArena, CacheVersion, EngineBudget, PoolKind};

#[path = "outside_roll_model.rs"]
mod model;

use self::model::{Event, Rules, Save, State};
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

/// How a process of the service ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// By the driver's close, as an orderly stop of the hosted runtime closes it.
    Order,
    /// It sends no further frame.
    Silent,
}

/// What becomes of the frames that stood on the way to the owner when a process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Late {
    InTime,
    /// Delivered one round behind the next process's READY, or 5 s behind the end where no process follows.
    Behind,
    Lost,
}

/// What each later process of a host is built over.
struct Home<'m> {
    endpoint: EndpointConfig,
    packets: &'m BufferArena<TestPlatform>,
    receive: &'m PacketPool<'m>,
    sourcing: &'m BufferArena<TestPlatform>,
    releases: &'m Releases,
}

/// One host of the service: its address, and the client process that stands there, if any.
struct Host<'m> {
    driver: Option<Driver<'m, LinkEnd<'m>>>,
    net: Rc<RefCell<Net<'m>>>,
    address: LinkEnd<'m>,
    homes: Vec<Home<'m>>,
    started: u8,
    kept: Vec<Vec<u8>>,
    /// Each kind of frame toward the owner behind the process's last turn, and each body offset it ever sent.
    sent: Vec<Kind>,
    offsets: BTreeSet<u64>,
    /// The kinds that the case takes off the way to the owner, for a later [`Zone::deliver_kept`].
    gate: &'static [Kind],
    /// While `Some`, each datagram that left toward the owner.
    tap: Option<Vec<Vec<u8>>>,
}

struct Zone<'s, 'm> {
    /// The resends of a put's frame before its client gives it up.
    upload_attempts: u32,
    hosts: [Host<'m>; 2],
    owner: TestOwner<'s, 'm, 'm>,
    control: SimControl,
    coverage: StoreClient<Shared, MemLog>,
    turn: u64,
    /// The device keeps each write it is given, and the store each page write.
    writes_held: bool,
    /// The rounds between two page jobs of the owner.
    pages: u64,
    /// The rounds between two ticks of the device.
    pace: u64,
    pages_held: bool,
}

/// The deadline of a request that no case ends by its deadline.
const LONG_US: u64 = 60_000_000;
const LIFE_MS: u32 = 7_200_000;

/// The object of `version`: 25 fragments, more than one window, that name the version in their first bytes.
fn object(version: u64, len: usize) -> Vec<u8> {
    let mut bytes = vec![version as u8; len];
    bytes[..8].copy_from_slice(&version.to_le_bytes());
    bytes
}

/// The key of a name, spread over the coverage's pages as a digest is.
fn name_key(name: u32) -> [u8; 32] {
    let mut key = [0x5A; 32];
    let spread = u64::from(name).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    key[..8].copy_from_slice(&spread.to_le_bytes());
    key[8..12].copy_from_slice(&name.to_le_bytes());
    key
}

/// What a request answered: the version that a get's bytes name, or its outcome and status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Answer {
    Version(u64),
    Miss,
    Done,
    Ended(u8, Option<u16>),
}

fn answer(terminal: &Terminal) -> Answer {
    match terminal.outcome {
        Outcome::Complete => {
            let bytes = terminal.bytes();
            let version = u64::from_le_bytes(bytes[..8].try_into().expect("a version"));
            assert!(
                bytes[8..].iter().all(|byte| *byte == version as u8),
                "the object is whole"
            );
            Answer::Version(version)
        }
        Outcome::Missing => Answer::Miss,
        Outcome::Published | Outcome::Acknowledged => Answer::Done,
        other => Answer::Ended(other as u8, terminal.status.map(|status| status as u16)),
    }
}

/// Runs `body` over a zone of seed `seed` whose hosts have memory for `processes` processes each.
fn zone(seed: u64, processes: usize, body: impl FnOnce(&mut Zone<'_, '_>)) {
    let _sessions = crate::storage::restart_sessions();
    crate::storage::store_tests::PAGES.set(64);
    let puts = PLANNED.put.puts;
    let reads = PLANNED.request_slots - puts;
    let shape = Shape {
        units: 960,
        slots: 32,
    };
    let mut storage = sequence_storage_for_puts(
        LIMITS.body_cap as usize,
        shape,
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
    let count = 2 * processes;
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
            homes: (0..processes)
                .map(|at| {
                    let at = host * processes + at;
                    Home {
                        endpoint,
                        packets: &packets[at],
                        receive: &pools[at],
                        sourcing: &sourcing[at],
                        releases: &boards[at],
                    }
                })
                .collect(),
            started: 0,
            kept: Vec::new(),
            sent: Vec::new(),
            offsets: BTreeSet::new(),
            gate: &[],
            tap: None,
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
    body(&mut Zone {
        hosts,
        owner,
        control,
        coverage,
        upload_attempts: client_config(0).upload.attempts,
        turn: 0,
        writes_held: false,
        pages: 1,
        pace: 1,
        pages_held: false,
    });
}

impl Zone<'_, '_> {
    fn now(&self) -> u64 {
        self.turn * ROUND_US
    }

    /// Starts the next process of `host`, under the host's principal and a boot nonce of its own.
    fn start(&mut self, host: usize) {
        let at = &mut self.hosts[host];
        assert!(at.driver.is_none(), "one process a host");
        let home = at.homes.pop().expect("memory for one more process");
        at.started += 1;
        at.offsets.clear();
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
                attempts: self.upload_attempts,
                ..base.upload
            },
            ..base
        };
        let config = DriverConfig {
            clients: &[client],
            entries: 16,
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
        let nonce = fixed(0x40 * (host as u8 + 1) + at.started);
        let end = at.address.rejoin();
        let driver = Driver::new(config, memory, end, keys, 1, &mut budget, nonce);
        at.driver = Some(driver.expect("the driver builds"));
    }

    /// Ends the process of `host`, and gives the frames it has on the way the fate `late`.
    fn stop(&mut self, host: usize, stop: Stop, late: Late) {
        let now = self.now();
        let at = &mut self.hosts[host];
        let driver = at.driver.take().expect("a process stands");
        match stop {
            Stop::Order => drop(driver.close(now)),
            Stop::Silent => drop(driver),
        }
        let kept = &mut at.kept;
        at.net.borrow_mut().retain(1, |bytes| {
            if late == Late::Behind {
                kept.push(bytes.to_vec());
            }
            late == Late::InTime
        });
    }

    /// Delivers the frames kept from the ended processes of `host`.
    fn deliver_kept(&mut self, host: usize) {
        let at = &mut self.hosts[host];
        for frame in at.kept.drain(..) {
            at.net.borrow_mut().inject(1, &frame);
        }
    }

    /// The links' advance and each process's turn. What the owner sent to a host with no process vanishes.
    fn drive(&mut self) {
        let (turn, now) = (self.turn, self.now());
        for host in &mut self.hosts {
            host.net.borrow_mut().advance(turn);
            host.sent.clear();
            let Some(driver) = host.driver.as_mut() else {
                host.net.borrow_mut().clear(0);
                continue;
            };
            driver.turn(now);
            let (sent, offsets) = (&mut host.sent, &mut host.offsets);
            let (gate, kept) = (host.gate, &mut host.kept);
            let tap = &mut host.tap;
            host.net.borrow_mut().retain(1, |bytes| {
                if let Some(tap) = tap {
                    tap.push(bytes.to_vec());
                }
                if let Some(header) = Message::decode(0, 1, 0, bytes).header {
                    sent.push(header.kind);
                    if header.kind == Kind::PutData {
                        offsets.insert(header.offset);
                    }
                }
                let kind = Message::decode(0, 1, 0, bytes)
                    .header
                    .map(|header| header.kind);
                let taken = kind.is_some_and(|kind| gate.contains(&kind));
                if taken {
                    kept.push(bytes.to_vec());
                }
                !taken
            });
        }
    }

    /// The device's and the owner's turn, with its page writes.
    fn own(&mut self) {
        let now = self.now();
        for command in self.control.held() {
            let write = matches!(command.operation, crate::storage::Operation::Write);
            if write && !command.posted {
                if self.writes_held {
                    let _ = self.control.try_hold(command.token);
                } else {
                    self.control.release(command.token);
                }
            }
        }
        if self.turn.is_multiple_of(self.pace) {
            self.control.tick(64);
        }
        self.owner.poll(now);
        if !self.pages_held && self.turn.is_multiple_of(self.pages) {
            let covered = (self.owner).cover_pending(&mut self.coverage, &mut Vec::new(), now);
            assert!(covered.is_ok(), "the owner keeps its fencing");
        }
        self.turn += 1;
    }

    fn round(&mut self) {
        self.drive();
        self.own();
    }

    fn rounds(&mut self, rounds: u64) {
        for _ in 0..rounds {
            self.round();
        }
    }

    /// Rounds until `met`, at most `most`; the rounds it took.
    fn until(&mut self, most: u64, what: &str, met: impl Fn(&Self) -> bool) -> u64 {
        for taken in 0..most {
            if met(self) {
                return taken;
            }
            self.round();
        }
        panic!("{what} within {most} rounds")
    }

    /// Turns until a frame of `kind` left host 0, with that round's owner side still to run.
    fn leave(&mut self, kind: Kind) {
        for _ in 0..100 {
            self.drive();
            if self.hosts[0].sent.contains(&kind) {
                return;
            }
            self.own();
        }
        panic!("a frame of the kind leaves")
    }

    /// Whether the process of `host` holds an active session.
    fn ready(&self, host: usize) -> bool {
        (self.hosts[host].driver.as_ref()).is_some_and(|driver| driver.session_generation(0) > 0)
    }

    fn submit(
        &mut self,
        host: usize,
        (name, request, bytes): (u32, Request, &[u8]),
        wait_us: u64,
    ) -> Option<OperationId> {
        let mut buffer = vec![0; (LIMITS.metadata_cap + LIMITS.body_cap) as usize];
        buffer[..bytes.len()].copy_from_slice(bytes);
        let now = self.now();
        let submit = Submit {
            key: name_key(name),
            request,
            intended_us: now,
            attempted_us: now,
            deadline_us: now + wait_us,
            buffer: buffer.into(),
        };
        let driver = self.hosts[host].driver.as_mut().expect("a process stands");
        driver.submit(submit, now).ok()
    }

    fn get(&mut self, host: usize, name: u32, wait_us: u64) -> OperationId {
        (self.submit(host, (name, Request::Get, &[]), wait_us)).expect("room for a get")
    }

    fn purge(&mut self, host: usize, name: u32, high: u64, wait_us: u64) -> OperationId {
        let request = Request::Invalidate { low: 1, high };
        (self.submit(host, (name, request, &[]), wait_us)).expect("room for a purge")
    }

    fn put(
        &mut self,
        host: usize,
        (name, version): (u32, u64),
        len: usize,
        us: u64,
    ) -> OperationId {
        let request = Request::Put {
            version: CacheVersion(version),
            metadata_len: 0,
            body_len: len as u32,
            ttl_ms: LIFE_MS,
        };
        (self.submit(host, (name, request, &object(version, len)), us)).expect("room for a put")
    }

    fn take(&mut self, host: usize, id: OperationId) -> Option<Terminal> {
        match self.hosts[host].driver.as_mut()?.take(id) {
            Taken::Done(terminal) => Some(terminal),
            _ => None,
        }
    }

    /// Rounds until the request ends, and what it answered.
    fn end(&mut self, host: usize, id: OperationId) -> Answer {
        for _ in 0..2_000_000 {
            if let Some(terminal) = self.take(host, id) {
                return answer(&terminal);
            }
            self.round();
        }
        panic!("the request ends")
    }

    /// The owner's records of `host`'s principal: live and draining.
    fn places(&self, host: usize) -> (u32, u32) {
        let census = self.owner.peer_census(PeerId(host as u16));
        (census.active, census.draining)
    }

    /// Whether the owner's newest frames toward `host` hold one of `kind`.
    fn answered(&self, host: usize, kind: Kind) -> bool {
        let mut found = false;
        self.hosts[host].net.borrow_mut().retain(0, |bytes| {
            let header = Message::decode(0, 1, 0, bytes).header;
            found |= header.is_some_and(|header| header.kind == kind);
            true
        });
        found
    }
}

/// Where the old process stands when it ends. Every case is about key 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    /// A put of version 1 to an empty key: its BEGIN is on the way.
    PutBegun,
    /// The owner granted it, and the client has not read the grant.
    PutGranted,
    /// Its first window is on the way: 16 of 25 fragments.
    PutHalf,
    /// Its last fragment is on the way.
    PutSent,
    /// The owner has every byte, and the device keeps the writes for 20 ms more.
    PutWriting,
    /// Published, and the answer is on the way.
    PutAnswered,
    /// Version 2 is committed and nothing is sent: version 1 stands at the owner in this case and in the next three.
    SaveCommitted,
    PurgeSent,
    /// The owner holds the purge, and its page write goes out 20 ms later.
    PurgeHeld,
    PurgeAnswered,
    /// A get waits behind the other process's fill, which ends 200 ms later.
    GetParked,
    /// A get of version 1 whose first fragments are on the way.
    GetUnderWay,
}

const EVERY: [At; 12] = [
    At::PutBegun,
    At::PutGranted,
    At::PutHalf,
    At::PutSent,
    At::PutWriting,
    At::PutAnswered,
    At::SaveCommitted,
    At::PurgeSent,
    At::PurgeHeld,
    At::PurgeAnswered,
    At::GetParked,
    At::GetUnderWay,
];

const LEN: usize = 200_000;

impl Zone<'_, '_> {
    /// Brings host 0's process to `at` with a put deadline of `wait_us`. Returns the origin's version of key 1, and
    /// whether the round's owner side is still to run.
    fn stand(&mut self, at: At, wait_us: u64) -> (u64, bool) {
        let put = matches!(
            at,
            At::PutBegun
                | At::PutGranted
                | At::PutHalf
                | At::PutSent
                | At::PutWriting
                | At::PutAnswered
        );
        if !put && at != At::GetParked {
            let filled = self.put(0, (1, 1), LEN, LONG_US);
            assert_eq!(self.end(0, filled), Answer::Done);
            self.rounds(50);
        }
        match at {
            At::PutBegun => {
                let _ = self.put(0, (1, 1), LEN, wait_us);
                self.leave(Kind::PutBegin);
                (1, true)
            }
            At::PutGranted => {
                let _ = self.put(0, (1, 1), LEN, wait_us);
                self.until(100, "the grant", |zone| zone.answered(0, Kind::PutReady));
                (1, false)
            }
            At::PutHalf | At::PutSent => {
                let _ = self.put(0, (1, 1), LEN, wait_us);
                let want = if at == At::PutHalf { 16 } else { 25 };
                for _ in 0..1_000 {
                    self.drive();
                    if self.hosts[0].offsets.len() >= want {
                        return (1, true);
                    }
                    self.own();
                }
                panic!("{want} fragments left")
            }
            At::PutWriting => {
                self.writes_held = true;
                let _ = self.put(0, (1, 1), LEN, wait_us);
                self.until(1_000, "every fragment", |zone| {
                    zone.hosts[0].offsets.len() == 25
                });
                self.rounds(20);
                (1, false)
            }
            At::PutAnswered => {
                let _ = self.put(0, (1, 1), LEN, wait_us);
                self.until(1_000, "the result", |zone| {
                    zone.answered(0, Kind::PutResult)
                });
                (1, false)
            }
            At::SaveCommitted => (2, false),
            At::PurgeSent => {
                let _ = self.purge(0, 1, 1, wait_us);
                self.leave(Kind::Invalidate);
                (2, true)
            }
            At::PurgeHeld => {
                self.pages_held = true;
                let _ = self.purge(0, 1, 1, wait_us);
                self.rounds(5);
                assert_eq!(self.owner.held_invalidations(), 1);
                (2, false)
            }
            At::PurgeAnswered => {
                let _ = self.purge(0, 1, 1, wait_us);
                self.until(100, "the receipt", |zone| {
                    zone.answered(0, Kind::Invalidated)
                });
                (2, false)
            }
            At::GetParked => {
                self.writes_held = true;
                let _ = self.put(1, (1, 1), LEN, LONG_US);
                self.until(1_000, "the fill", |zone| zone.hosts[1].offsets.len() == 25);
                let _ = self.get(0, 1, wait_us);
                self.until(100, "the park", |zone| zone.owner.parked_count() == 1);
                (1, false)
            }
            At::GetUnderWay => {
                let _ = self.get(0, 1, wait_us);
                self.until(100, "the object", |zone| zone.answered(0, Kind::Data));
                (1, false)
            }
        }
    }
}

/// One end of one process, and what follows it.
#[derive(Debug, Clone, Copy)]
struct Case {
    at: At,
    stop: Stop,
    late: Late,
    /// The next process's start behind the end; `None` for a host that does not come back.
    next_us: Option<u64>,
    /// The deadline of the request that the end meets.
    wait_us: u64,
}

/// A run of `case` up to the end of host 0's process, then `each` behind every round until it returns true. It
/// takes the zone, the origin's version and the microseconds since the end.
fn behind(case: Case, mut each: impl FnMut(&mut Zone<'_, '_>, u64, u64) -> bool) {
    zone(0x0B08, 2, |zone| {
        zone.start(0);
        zone.start(1);
        zone.until(1_000, "both sessions", |zone| {
            zone.ready(0) && zone.ready(1)
        });
        let (origin, half) = zone.stand(case.at, case.wait_us);
        let ended = zone.turn;
        zone.stop(0, case.stop, case.late);
        if half {
            zone.own();
        }
        let held_us = if case.at == At::GetParked {
            200_000
        } else {
            20_000
        };
        let mut delivered = false;
        for _ in 0..1_000_000 {
            let since = (zone.turn - ended) * ROUND_US;
            if since >= held_us {
                (zone.writes_held, zone.pages_held) = (false, false);
            }
            if zone.hosts[0].started == 1 && case.next_us.is_some_and(|next| since >= next) {
                zone.start(0);
            }
            let due = match case.next_us {
                Some(_) => zone.ready(0),
                None => since >= 5_000_000,
            };
            if each(zone, origin, since) {
                return;
            }
            if due && !delivered {
                delivered = true;
                zone.deliver_kept(0);
            }
            zone.round();
        }
        panic!("the case ends: {case:?}")
    });
}

/// What a case's reads saw, times in microseconds behind the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reads {
    ready_us: Option<u64>,
    /// The next process's first get, two rounds behind its READY, and the time of its answer.
    next: Option<(Answer, u64)>,
    /// The other process's get at the end, and the time of its answer.
    beside: (Answer, u64),
    /// The other process's get 1 ms behind the late frames.
    later: (Answer, u64),
}

fn reads(case: Case) -> Reads {
    let (mut ready_us, mut settled) = (None, None);
    let mut asked: [Option<(usize, OperationId)>; 3] = [None; 3];
    let mut got: [Option<(Answer, u64)>; 3] = [None; 3];
    behind(case, |zone, _, since| {
        for (asked, got) in asked.iter().zip(&mut got) {
            if let (Some((host, id)), None) = (*asked, *got)
                && let Some(terminal) = zone.take(host, id)
            {
                *got = Some((answer(&terminal), since));
            }
        }
        if asked[0].is_none() {
            asked[0] = Some((1, zone.get(1, 1, LONG_US)));
        }
        if case.next_us.is_some() && ready_us.is_none() && zone.ready(0) {
            ready_us = Some(since);
        }
        if settled.is_none() && (ready_us.is_some() || case.next_us.is_none() && since >= 5_000_000)
        {
            settled = Some(since);
        }
        if let Some(settled) = settled {
            if case.next_us.is_some() && asked[1].is_none() && since >= settled + 2 * ROUND_US {
                asked[1] = Some((0, zone.get(0, 1, LONG_US)));
            }
            if asked[2].is_none() && since >= settled + 1_000 {
                asked[2] = Some((1, zone.get(1, 1, LONG_US)));
            }
        }
        got[0].is_some() && got[2].is_some() && (got[1].is_some() || case.next_us.is_none())
    });
    Reads {
        ready_us,
        next: got[1],
        beside: got[0].expect("answered"),
        later: got[2].expect("answered"),
    }
}

/// The other process's puts of the origin's version, one each 10 ms from the end until one is published: when it was
/// published, the answers of those before it, and what both processes then read.
fn filled(case: Case) -> (u64, Vec<(Answer, u32)>, Vec<Answer>) {
    let (mut out, mut next, mut done) = (None, 0, None);
    let mut refused: Vec<(Answer, u32)> = Vec::new();
    let (mut checks, mut read) = (Vec::new(), Vec::new());
    behind(case, |zone, origin, since| {
        if let Some(id) = out
            && let Some(terminal) = zone.take(1, id)
        {
            out = None;
            match answer(&terminal) {
                Answer::Done => done = Some(since),
                other => match refused.iter_mut().find(|(seen, _)| *seen == other) {
                    Some((_, count)) => *count += 1,
                    None => refused.push((other, 1)),
                },
            }
        }
        if out.is_none() && done.is_none() && since >= next {
            next = since + 10_000;
            out = Some(zone.put(1, (1, origin), LEN, LONG_US));
        }
        let settled = case.next_us.is_none_or(|_| zone.ready(0));
        if done.is_some_and(|done| since >= done + 5_000) && settled && checks.is_empty() {
            checks.push((1, zone.get(1, 1, LONG_US)));
            if case.next_us.is_some() {
                checks.push((0, zone.get(0, 1, LONG_US)));
            }
        }
        for (host, id) in &checks {
            read.extend(zone.take(*host, *id).map(|terminal| answer(&terminal)));
        }
        !checks.is_empty() && read.len() == checks.len()
    });
    (done.expect("published"), refused, read)
}

/// When the owner holds no record of the old process, its puts, gets and purges alike.
fn freed(case: Case) -> u64 {
    let mut freed = None;
    behind(case, |zone, _, since| {
        let empty = zone.places(0) == (0, 0) && zone.owner.held_invalidations() == 0;
        // The next process asks for nothing, so every record of its principal is the old process's.
        if empty && freed.is_none() {
            freed = Some(since);
        }
        if !empty {
            freed = None;
        }
        freed.is_some_and(|freed| since >= freed + 10_000)
            && (case.late != Late::Behind || zone.hosts[0].kept.is_empty())
    });
    freed.expect("the places are free")
}

/// Every end of part 2 under every stop, every fate of the frames and every start of the next process.
fn cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for at in EVERY {
        for next_us in [Some(0), Some(700_000), Some(31_000_000), None] {
            for stop in [Stop::Order, Stop::Silent] {
                for late in [Late::InTime, Late::Behind, Late::Lost] {
                    cases.push(Case {
                        at,
                        stop,
                        late,
                        next_us,
                        wait_us: LONG_US,
                    });
                }
            }
        }
    }
    cases
}

#[test]
fn outside_rows_of_every_end() {
    let cases = cases();
    let rows = spread(cases.len() as u64, |at| {
        let case = cases[at as usize];
        (reads(case), filled(case), freed(case))
    });
    for (case, (reads, filled, freed)) in cases.iter().zip(rows) {
        println!(
            "ROW {:?} {:?} {:?} next={:?} ready={:?} new={:?} beside={:?} later={:?} filled={} refused={:?} read={:?} freed={}",
            case.at,
            case.stop,
            case.late,
            case.next_us,
            reads.ready_us,
            reads.next,
            reads.beside,
            reads.later,
            filled.0,
            filled.1,
            filled.2,
            freed
        );
        if matches!(case.at, At::PurgeHeld | At::PurgeAnswered) {
            let old = Answer::Version(1);
            assert!(
                reads.later.0 != old && reads.next.is_none_or(|next| next.0 != old),
                "a get behind the owner's hold of a purge answered the purged version: {case:?}"
            );
        }
        // The owner's longest wait counts from its admission of the BEGIN, which a late frame moves by 5 s.
        let late = case.late == Late::Behind && case.next_us.is_none();
        let bound = 30_000_000 + 5_000_000 * u64::from(late) + 1_000;
        assert!(freed <= bound && filled.0 <= bound + 10_000, "{case:?}");
    }
}

/// One key's objects in a walk: one fragment each.
const SMALL: usize = 4_000;

/// A walk of the model on the owner: the state that the model reached, and the requests on the way.
struct Walker {
    state: State,
    purges: [Option<OperationId>; 2],
    puts: [Option<OperationId>; 2],
    gets: u64,
    hits: u64,
}

impl Zone<'_, '_> {
    fn kept_of(&self, host: usize, kind: Kind) -> bool {
        let of = |frame: &Vec<u8>| {
            Message::decode(0, 1, 0, frame)
                .header
                .map(|header| header.kind)
        };
        self.hosts[host]
            .kept
            .iter()
            .any(|frame| of(frame) == Some(kind))
    }

    /// Delivers the kept frames of `kind` alone.
    fn deliver_of(&mut self, host: usize, kind: Kind) {
        let at = &mut self.hosts[host];
        let of = |frame: &Vec<u8>| {
            Message::decode(0, 1, 0, frame)
                .header
                .map(|header| header.kind)
        };
        let (now, later): (Vec<_>, Vec<_>) =
            at.kept.drain(..).partition(|frame| of(frame) == Some(kind));
        at.kept = later;
        for frame in now {
            at.net.borrow_mut().inject(1, &frame);
        }
        let gate = at.gate;
        at.gate = match kind {
            Kind::PutData => &[Kind::Invalidate],
            _ => &[Kind::PutData],
        };
        self.round();
        self.hosts[host].gate = gate;
    }

    /// Runs `event` of the model on the owner, and holds what the owner answers to the model's answer.
    fn walk(&mut self, walker: &mut Walker, rules: Rules, event: Event) {
        let before = walker.state;
        let (state, answer) = before.next(rules, event).expect("the event can come");
        walker.state = state;
        let what = |zone: &Self| format!("{event:?} at {} us, {before:?}", zone.now());
        match event {
            Event::Save(p) | Event::Purge(p) => {
                let at = usize::from(p);
                let high = match state.processes[at].save {
                    Save::Fencing(high) | Save::Purging(high) => high,
                    _ => return,
                };
                walker.purges[at] = Some(self.purge(at, 1, high.into(), LONG_US));
                self.until(100, "the purge leaves", |zone| {
                    zone.kept_of(at, Kind::Invalidate)
                });
            }
            Event::Answer(p) => {
                let at = usize::from(p);
                self.deliver_of(at, Kind::Invalidate);
                let purge = walker.purges[at].take().expect("a purge");
                assert_eq!(self.end(at, purge), Answer::Done, "{}", what(self));
            }
            Event::Pay(p) => {
                let at = usize::from(p);
                let Some(high) = before.found(rules, at) else {
                    return;
                };
                let purge = self.purge(at, 1, high.into(), LONG_US);
                self.until(100, "the purge leaves", |zone| {
                    zone.kept_of(at, Kind::Invalidate)
                });
                self.deliver_of(at, Kind::Invalidate);
                assert_eq!(self.end(at, purge), Answer::Done, "{}", what(self));
            }
            Event::Get(p) => {
                let at = usize::from(p);
                let get = self.get(at, 1, LONG_US);
                let expected = match answer.expect("a get answers") {
                    0 => Answer::Miss,
                    version => Answer::Version(version.into()),
                };
                assert_eq!(self.end(at, get), expected, "{}", what(self));
                walker.gets += 1;
                walker.hits += u64::from(expected != Answer::Miss);
            }
            Event::Put(p) => {
                let at = usize::from(p);
                let (version, _) = before.processes[at].fill.expect("a fill");
                let put = self.put(at, (1, version.into()), SMALL, LONG_US);
                if state.processes[at].fill.is_some() {
                    walker.puts[at] = Some(put);
                    self.until(1_000, "the put leaves", |zone| {
                        zone.kept_of(at, Kind::PutData)
                    });
                } else {
                    let refused = self.end(at, put);
                    let fenced = version <= before.fence;
                    let status = if fenced {
                        Status::Contended
                    } else {
                        Status::InProgress
                    };
                    assert_eq!(
                        refused,
                        Answer::Ended(6, Some(status as u16)),
                        "{}",
                        what(self)
                    );
                }
            }
            Event::Publish(p) => {
                let at = usize::from(p);
                let (version, _) = before.processes[at].fill.expect("a fill");
                self.deliver_of(at, Kind::PutData);
                let put = walker.puts[at].take().expect("a put");
                let expected = if version > before.fence {
                    Answer::Done
                } else {
                    Answer::Ended(6, Some(Status::Contended as u16))
                };
                assert_eq!(self.end(at, put), expected, "{}", what(self));
            }
            Event::End(p) => {
                let at = usize::from(p);
                let stop = if rules.waits {
                    Stop::Order
                } else {
                    Stop::Silent
                };
                self.stop(at, stop, Late::InTime);
                (walker.purges[at], walker.puts[at]) = (None, None);
                self.rounds(2);
            }
            Event::Start(p) => {
                let at = usize::from(p);
                self.start(at);
                self.until(1_000, "the session", |zone| zone.ready(at));
                // What the process before left on the way arrives behind the new session.
                let gate = std::mem::take(&mut self.hosts[at].gate);
                self.deliver_kept(at);
                self.round();
                self.hosts[at].gate = gate;
                self.rounds(3);
            }
            Event::LatePurge(p) => {
                self.deliver_of(usize::from(p), Kind::Invalidate);
                self.rounds(5);
            }
            Event::LatePut(p) => {
                let at = usize::from(p);
                self.deliver_of(at, Kind::PutData);
                self.until(2_000, "the put ends", |zone| zone.places(at) == (0, 0));
            }
            Event::Commit(_) | Event::LateCommit(_) | Event::LostCommit(_) => {}
        }
    }
}

/// Runs `walk` on a zone, or a walk of `steps` events drawn from `seed` where it is `None`. Returns the walker at
/// the walk's end, behind a last get of each process that is up and that no open put would hold.
fn walked(rules: Rules, walk: Option<&[Event]>, (seed, steps): (u64, usize)) -> Walker {
    let mut end = None;
    let mut draws = SplitMix64::new(seed);
    let events = model::events();
    zone(0x0B09, 1 + usize::from(rules.ends), |zone| {
        zone.upload_attempts = 100_000;
        for host in 0..2 {
            zone.hosts[host].gate = &[Kind::PutData, Kind::Invalidate];
            zone.start(host);
        }
        zone.until(1_000, "both sessions", |zone| {
            zone.ready(0) && zone.ready(1)
        });
        let mut walker = Walker {
            state: State::first(),
            purges: [None; 2],
            puts: [None; 2],
            gets: 0,
            hits: 0,
        };
        for step in 0..walk.map_or(steps, <[Event]>::len) {
            let event = match walk {
                Some(walk) => walk[step],
                None => {
                    let can = |event: &&Event| walker.state.next(rules, **event).is_some();
                    let open: Vec<_> = events.iter().filter(can).collect();
                    *open[(draws.next_u64() % open.len() as u64) as usize]
                }
            };
            zone.walk(&mut walker, rules, event);
        }
        for p in 0..2 {
            if walker.state.next(rules, Event::Get(p)).is_some() {
                let state = walker.state;
                zone.walk(&mut walker, rules, Event::Get(p));
                walker.state = state;
            }
        }
        end = Some(walker);
    });
    end.expect("the walk ran")
}

/// Every set of rules: the states, the shortest walk to a stale state of rest on the owner, and walks by lot.
#[test]
fn outside_rows_of_the_debt() {
    let walks: u64 = std::env::var("ROLL_WALKS").map_or(20, |walks| walks.parse().unwrap());
    for (at, rules) in model::sets(2).into_iter().enumerate() {
        let found = model::explore(rules);
        let on_the_owner: Vec<_> = (found.walks.iter().flatten())
            .map(|walk| {
                let end = walked(rules, Some(walk), (0, 0));
                assert!(
                    end.state.stale() && end.hits > 0,
                    "the walk ends stale on the owner"
                );
                walk.len()
            })
            .collect();
        let drawn = spread(walks, |seed| {
            let wide = Rules {
                saves: 30,
                ends: 8,
                ..rules
            };
            let end = walked(wide, None, ((at as u64) << 32 | seed, 60));
            (end.gets, end.hits)
        });
        let (gets, hits) = (drawn.iter()).fold((0, 0), |sum, end| (sum.0 + end.0, sum.1 + end.1));
        println!(
            "DEBT {rules:?} states={} rest={:?} stale={:?} shut={:?} stale_walks_on_the_owner={on_the_owner:?} drawn={walks} gets={gets} hits={hits}",
            found.states, found.rest, found.stale, found.shut
        );
    }
}

/// How a process of the deploy goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quit {
    /// It is killed under its load.
    Killed,
    /// `stop` under its load.
    Stopped,
    /// It takes no new work, cancels its gets and its puts, waits for its saves, and stops once its table is empty.
    Cancelled,
    /// It takes no new work, waits for every answer and then stops.
    Drained,
}

/// One host's step of a deploy under load, with the other process of the same owner as its witness.
#[derive(Debug, Clone, Copy)]
struct Deploy {
    quit: Quit,
    /// From the old process's end to the next one's start.
    gap_us: u64,
    get_us: u64,
    put_us: u64,
    /// The rounds between two ticks of the device, and between two saves of one process.
    pace: u64,
    save: u64,
    body: usize,
    /// The rounds between two page jobs of the owner, and whether a save purges ahead of its commit.
    pages: u64,
    purge_first: bool,
    /// The names that the service asks for, each as often.
    names: u32,
}

/// The gets that each process keeps in flight: its places at the owner.
const READERS: usize = 4;

/// A save of one name behind version `from`.
struct Saving {
    name: u32,
    from: u64,
    step: Step,
}

enum Step {
    /// The commit's answer is back in this round.
    Commit(u64),
    Purge(OperationId),
}

/// The origin's versions, and the commits on the way to it: a name, the version it follows and the round it lands in.
struct Origin {
    versions: Vec<u64>,
    landing: Vec<(u32, u64, u64)>,
}

/// The rounds from a commit's send to its landing, and from there to its answer: 1 ms each.
const STORE: u64 = 10;

impl Origin {
    fn version(&self, name: u32) -> u64 {
        self.versions[name as usize - 1]
    }

    fn land(&mut self, turn: u64) {
        let versions = &mut self.versions;
        self.landing.retain(|(name, from, at)| {
            let version = &mut versions[*name as usize - 1];
            if *at <= turn && *version == *from {
                *version += 1;
            }
            *at > turn
        });
    }
}

/// One process's work: gets of names drawn evenly, a put behind each miss where one of its two put places is free,
/// and a save each so many rounds, which commits and then purges.
#[derive(Default)]
struct Work {
    gets: Vec<(u32, u64, OperationId)>,
    puts: Vec<(u32, OperationId)>,
    saves: Vec<Saving>,
    /// It begins no further save.
    saved: bool,
    idle: bool,
}

/// What the other process saw between the end and the next process's READY.
#[derive(Debug, Clone, Default)]
struct Witness {
    /// Its gets that were answered, in the 100 ms ahead of the end and between the end and the READY.
    ahead: u64,
    during: u64,
    during_us: u64,
    /// The gets that took more than 100 ms, their names and the longest.
    slow: u64,
    names: BTreeSet<u32>,
    longest_us: u64,
    /// The puts of the old process that the owner still held 50 ms behind the end, or at the next start.
    held: u32,
    /// The time from the old process's last new request to its end.
    drain_us: u64,
    /// The names whose object is older than the origin's once everything rests, and the old process's open saves.
    stale: u32,
    open_saves: u32,
    /// The names that no put of the origin's version fills.
    shut: u32,
    /// The longest time in which none of its gets was answered.
    silence_us: u64,
}

fn deployed(deploy: Deploy, seed: u64) -> Witness {
    let mut seen = Witness::default();
    zone(seed, 2, |zone| {
        let mut draws = SplitMix64::new(seed);
        let mut origin = Origin {
            versions: vec![1; deploy.names as usize],
            landing: Vec::new(),
        };
        let mut work = [Work::default(), Work::default()];
        (zone.pace, zone.pages) = (deploy.pace, deploy.pages);
        zone.start(0);
        zone.start(1);
        zone.until(1_000, "both sessions", |zone| {
            zone.ready(0) && zone.ready(1)
        });
        let warm = zone.turn + 5_000 + draws.next_u64() % 2_000;
        let mut last = 0;
        let mut cancelled: Vec<OperationId> = Vec::new();
        let (mut ended, mut quitting, mut finished) = (None::<u64>, None::<u64>, None::<u64>);
        loop {
            let now = zone.turn;
            origin.land(now);
            if now == warm {
                quitting = Some(now);
                work[0].idle = true;
            }
            let empty =
                work[0].gets.is_empty() && work[0].puts.is_empty() && work[0].saves.is_empty();
            if ended.is_none() && quitting.is_some() && deploy.quit == Quit::Cancelled {
                let gone = work[0].gets.drain(..).map(|(_, _, id)| id);
                let gone: Vec<_> = gone
                    .chain(work[0].puts.drain(..).map(|(_, id)| id))
                    .collect();
                let driver = zone.hosts[0].driver.as_mut().expect("a process");
                for id in gone.iter().copied() {
                    driver.cancel(id);
                }
                cancelled.extend(gone);
            }
            // A cancelled request leaves the table once its end is read here, which a handle's cancel does by itself.
            cancelled.retain(|id| zone.take(0, *id).is_none());
            let held = (zone.hosts[0].driver.as_ref())
                .is_some_and(|driver| driver.counters().entries_in_use > 0);
            if ended.is_none()
                && let Some(from) = quitting
                && match deploy.quit {
                    Quit::Killed | Quit::Stopped => true,
                    Quit::Cancelled => empty && !held,
                    Quit::Drained => empty,
                }
            {
                seen.drain_us = (now - from) * ROUND_US;
                seen.open_saves = work[0].saves.len() as u32;
                let stop = if deploy.quit == Quit::Killed {
                    Stop::Silent
                } else {
                    Stop::Order
                };
                zone.stop(0, stop, Late::InTime);
                work[0] = Work {
                    idle: true,
                    ..Work::default()
                };
                ended = Some(now);
                // A save behind the end would purge what the old process left, so the witness makes none.
                work[1].saved = true;
            }
            if let Some(ended) = ended {
                if now == ended + (deploy.gap_us / ROUND_US).min(500) {
                    seen.held = zone.owner.put_occupancy().peers[0];
                }
                if zone.hosts[0].started == 1 && (now - ended) * ROUND_US >= deploy.gap_us {
                    zone.start(0);
                }
                if finished.is_none() && zone.ready(0) {
                    finished = Some(now);
                    seen.silence_us = seen.silence_us.max((now - last) * ROUND_US);
                    seen.during_us = (now - ended) * ROUND_US;
                }
                if finished.is_some_and(|finished| now >= finished + 500) {
                    work[1].idle = true;
                    if work[1].gets.is_empty()
                        && work[1].puts.is_empty()
                        && work[1].saves.is_empty()
                    {
                        break;
                    }
                }
            }
            for (host, work) in work.iter_mut().enumerate() {
                zone.serve(
                    host,
                    work,
                    &mut origin,
                    (deploy, &mut draws),
                    |zone, name, took, _| {
                        let at = zone.turn;
                        if host == 0 {
                            return;
                        }
                        let Some(name) = name else { return };
                        if ended.is_some() && finished.is_none() {
                            seen.silence_us = seen.silence_us.max((at - last) * ROUND_US);
                        }
                        last = at;
                        seen.ahead += u64::from(at < warm && at + 1_000 >= warm);
                        if ended.is_some() {
                            seen.during += u64::from(finished.is_none());
                            if took > 100_000 {
                                seen.slow += 1;
                                seen.names.insert(name);
                                seen.longest_us = seen.longest_us.max(took);
                            }
                        }
                    },
                );
            }
            zone.round();
        }
        origin.land(u64::MAX);
        for name in 1..=deploy.names {
            let get = zone.get(1, name, LONG_US);
            let version = origin.version(name);
            match zone.end(1, get) {
                Answer::Version(got) => seen.stale += u32::from(got < version),
                _ => {
                    let put = zone.put(1, (name, version), deploy.body, LONG_US);
                    let fenced = Answer::Ended(6, Some(Status::Contended as u16));
                    seen.shut += u32::from(zone.end(1, put) == fenced);
                }
            }
        }
    });
    seen
}

impl Zone<'_, '_> {
    /// Takes what ended of `work` and submits what follows it. `told` hears each ended get, and each refused put
    /// under no name.
    fn serve(
        &mut self,
        host: usize,
        work: &mut Work,
        origin: &mut Origin,
        (deploy, draws): (Deploy, &mut SplitMix64),
        mut told: impl FnMut(&Self, Option<u32>, u64, Answer),
    ) {
        if self.hosts[host].driver.is_none() || !self.ready(host) {
            return;
        }
        let mut missed = Vec::new();
        work.gets.retain(|(name, from, id)| {
            let Some(terminal) = self.take(host, *id) else {
                return true;
            };
            let answer = answer(&terminal);
            told(self, Some(*name), (self.turn - from) * ROUND_US, answer);
            if answer == Answer::Miss {
                missed.push(*name);
            }
            false
        });
        work.puts.retain(|(_, id)| {
            let Some(terminal) = self.take(host, *id) else {
                return true;
            };
            let answer = answer(&terminal);
            if answer != Answer::Done {
                told(self, None, 0, answer);
            }
            false
        });
        let turn = self.turn;
        work.saves.retain_mut(|saving| match saving.step {
            Step::Commit(back) if turn >= back => {
                let purge = !deploy.purge_first;
                if purge {
                    saving.step = Step::Purge(self.purge(host, saving.name, saving.from, LONG_US));
                }
                purge
            }
            Step::Commit(_) => true,
            Step::Purge(id) => {
                let Some(terminal) = self.take(host, id) else {
                    return true;
                };
                let done = answer(&terminal) == Answer::Done;
                if !done {
                    saving.step = Step::Purge(self.purge(host, saving.name, saving.from, LONG_US));
                } else if deploy.purge_first {
                    (origin.landing).push((saving.name, saving.from, turn + STORE));
                    saving.step = Step::Commit(turn + 2 * STORE);
                }
                !done || deploy.purge_first
            }
        });
        if work.idle {
            return;
        }
        for name in missed {
            if work.puts.len() < PLANNED.put.peer_puts as usize {
                let version = origin.version(name);
                work.puts.push((
                    name,
                    self.put(host, (name, version), deploy.body, deploy.put_us),
                ));
            }
        }
        if (self.turn + host as u64 * deploy.save / 2).is_multiple_of(deploy.save)
            && work.saves.len() < 8
            && !work.saved
        {
            let name = 1 + (draws.next_u64() % u64::from(deploy.names)) as u32;
            let from = origin.version(name);
            let step = if deploy.purge_first {
                Step::Purge(self.purge(host, name, from, LONG_US))
            } else {
                origin.landing.push((name, from, self.turn + STORE));
                Step::Commit(self.turn + 2 * STORE)
            };
            work.saves.push(Saving { name, from, step });
        }
        while work.gets.len() < READERS {
            let name = 1 + (draws.next_u64() % u64::from(deploy.names)) as u32;
            work.gets
                .push((name, self.turn, self.get(host, name, deploy.get_us)));
        }
    }
}

/// `each` over `0..count`, on as many threads as the host gives, in order.
fn spread<T: Send>(count: u64, each: impl Fn(u64) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(4, |threads| threads.get() as u64);
    let mut all: Vec<(u64, T)> = std::thread::scope(|scope| {
        let each = &each;
        let workers: Vec<_> = (0..threads.min(count))
            .map(|worker| {
                scope.spawn(move || {
                    (worker..count)
                        .step_by(threads as usize)
                        .map(|at| (at, each(at)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        (workers.into_iter())
            .flat_map(|worker| worker.join().expect("the run holds"))
            .collect()
    });
    all.sort_by_key(|(at, _)| *at);
    all.into_iter().map(|(_, result)| result).collect()
}

/// One host's step of a deploy, each run ended at an instant drawn from its seed.
#[test]
fn outside_rows_of_the_witness() {
    let runs: u64 = std::env::var("ROLL_RUNS").map_or(8, |runs| runs.parse().unwrap());
    let plain = Deploy {
        quit: Quit::Killed,
        gap_us: 5_000_000,
        get_us: LONG_US,
        put_us: LONG_US,
        pace: 10,
        save: 50,
        body: LEN,
        pages: 100,
        purge_first: false,
        names: 16,
    };
    let quits = [Quit::Killed, Quit::Stopped, Quit::Cancelled, Quit::Drained];
    let mut rows = Vec::new();
    for quit in quits {
        rows.push(Deploy { quit, ..plain });
    }
    for gap_us in [1_000_000, 40_000_000] {
        rows.push(Deploy { gap_us, ..plain });
    }
    for get_us in [50_000, 200_000, 1_000_000] {
        rows.push(Deploy { get_us, ..plain });
    }
    let put_us = 1_000_000;
    rows.push(Deploy { put_us, ..plain });
    for body in [4_000, 20_000] {
        rows.push(Deploy { body, ..plain });
    }
    for save in [200, 1_000] {
        rows.push(Deploy { save, ..plain });
    }
    for names in [64, 1_000] {
        for quit in [Quit::Killed, Quit::Cancelled] {
            rows.push(Deploy {
                quit,
                names,
                ..plain
            });
        }
    }
    for quit in quits {
        rows.push(Deploy {
            quit,
            purge_first: true,
            ..plain
        });
    }
    for pace in [1, 100] {
        rows.push(Deploy { pace, ..plain });
    }
    // The other process with the device to itself, beside its rate while both ask: no save, one name in 16.
    for body in [4_000, 20_000, LEN] {
        for pace in [1, 10] {
            rows.push(Deploy {
                quit: Quit::Drained,
                gap_us: 1_000_000,
                save: 1_000_000,
                body,
                pace,
                ..plain
            });
        }
    }
    for deploy in rows {
        let all = spread(runs, |seed| deployed(deploy, 0x0B0A_0000 + seed));
        let mut held = [0_u32; 3];
        let mut names = std::collections::BTreeMap::<usize, u32>::new();
        for seen in &all {
            held[seen.held as usize] += 1;
            *names.entry(seen.names.len()).or_default() += 1;
        }
        // The gets a second of the other process, by the puts that the old process left at the owner.
        let rate = |left: u32| {
            let of = || all.iter().filter(move |seen| seen.held == left);
            let gets: u64 = of().map(|seen| seen.during).sum();
            let us: u64 = of().map(|seen| seen.during_us).sum();
            (gets * 1_000_000).checked_div(us)
        };
        let sum = |of: fn(&Witness) -> u64| all.iter().map(of).sum::<u64>();
        let most = |of: fn(&Witness) -> u64| all.iter().map(of).max().unwrap_or(0);
        println!(
            "WITNESS {deploy:?} runs={runs} puts_left={held:?} slow_names={names:?} rate_ahead={} rate_during_by_puts_left={:?} slow={} longest_us={} drain_most_us={} open_saves={} most={} stale={} most={} runs_with_stale={} shut={} silence_us_by_puts_left={:?}",
            sum(|seen| seen.ahead) * 10 / runs,
            [rate(0), rate(1), rate(2)],
            sum(|seen| seen.slow),
            most(|seen| seen.longest_us),
            most(|seen| seen.drain_us),
            sum(|seen| seen.open_saves.into()),
            most(|seen| seen.open_saves.into()),
            sum(|seen| seen.stale.into()),
            most(|seen| seen.stale.into()),
            all.iter().filter(|seen| seen.stale > 0).count(),
            sum(|seen| seen.shut.into()),
            [0, 1, 2].map(|left| {
                let of = all.iter().filter(|seen| seen.held == left);
                let mut silent: Vec<_> = of.map(|seen| seen.silence_us).collect();
                silent.sort();
                (
                    silent.get(silent.len() / 2).copied(),
                    silent.last().copied(),
                )
            }),
        );
    }
}

/// The same ends under a put deadline of 2 s, and a host that stays away.
#[test]
fn outside_rows_of_a_deadline() {
    for at in [At::PutBegun, At::PutGranted, At::PutHalf, At::PutSent] {
        for wait_us in [2_000_000, 10_000_000, LONG_US] {
            let late = if at == At::PutSent {
                Late::Lost
            } else {
                Late::InTime
            };
            let case = Case {
                at,
                stop: Stop::Silent,
                late,
                next_us: None,
                wait_us,
            };
            let (reads, filled, freed) = (reads(case), filled(case), freed(case));
            println!(
                "DEADLINE {at:?} put_deadline={wait_us} beside={:?} filled={} freed={freed}",
                reads.beside, filled.0
            );
        }
    }
}

/// Every datagram that a process sent in its life arrives again behind the READY of the one that follows it. The old
/// process sent each kind of frame that a client sends.
#[test]
fn outside_rows_of_the_old_frames() {
    zone(0x0B0B, 3, |zone| {
        zone.hosts[0].tap = Some(Vec::new());
        zone.start(0);
        zone.start(1);
        zone.until(1_000, "both sessions", |zone| {
            zone.ready(0) && zone.ready(1)
        });
        let filled = zone.put(0, (1, 1), LEN, LONG_US);
        assert_eq!(zone.end(0, filled), Answer::Done);
        let hit = zone.get(0, 1, LONG_US);
        assert_eq!(zone.end(0, hit), Answer::Version(1));
        // A put whose bytes the device keeps, its cancel, and a get beside it that is given up.
        zone.writes_held = true;
        let put = zone.put(0, (2, 1), LEN, LONG_US);
        zone.rounds(30);
        let get = zone.get(0, 2, LONG_US);
        zone.rounds(400);
        for id in [get, put] {
            assert!(zone.hosts[0].driver.as_mut().unwrap().cancel(id));
        }
        zone.rounds(20);
        zone.writes_held = false;
        // The purge leaves last, and the owner takes it while the old process stands.
        let purge = zone.purge(0, 3, 9, LONG_US);
        assert_eq!(zone.end(0, purge), Answer::Done);
        let old = zone.hosts[0].tap.take().expect("the tap");
        zone.stop(0, Stop::Silent, Late::Lost);
        zone.start(0);
        zone.until(1_000, "the session", |zone| zone.ready(0));
        zone.rounds(50);
        let epoch = zone.owner.session_epoch(PeerId(0));
        let mut by: std::collections::BTreeMap<String, [u64; 4]> = Default::default();
        for frame in &old {
            let kind = Message::decode(0, 1, 0, frame)
                .header
                .expect("a frame")
                .kind;
            let before = zone.owner.report();
            zone.hosts[0].net.borrow_mut().inject(1, frame);
            zone.rounds(2);
            let after = zone.owner.report();
            let dropped = |of: crate::net::DropReason| {
                after.dropped_by[of as usize] - before.dropped_by[of as usize]
            };
            let row = by.entry(format!("{kind:?}")).or_default();
            row[0] += 1;
            row[1] += after.handled - before.handled;
            row[2] += dropped(crate::net::DropReason::Session);
            row[3] += dropped(crate::net::DropReason::Declined);
            assert_eq!(zone.owner.session_epoch(PeerId(0)), epoch, "{kind:?}");
            assert_eq!(zone.places(0), (0, 0), "{kind:?}");
            assert_eq!(zone.owner.held_invalidations(), 0, "{kind:?}");
        }
        for (kind, [sent, handled, session, declined]) in by {
            println!(
                "OLD {kind} sent={sent} handled={handled} refused_by_the_session={session} declined={declined}"
            );
        }
        let hit = zone.get(0, 1, LONG_US);
        assert_eq!(zone.end(0, hit), Answer::Version(1));
        println!("OLD the new session stands at epoch {epoch:?}");
        // The process behind the next one: the first process's HELLO is two processes old by then.
        zone.stop(0, Stop::Silent, Late::Lost);
        zone.start(0);
        zone.drive();
        let hello = |frame: &&Vec<u8>| {
            Message::decode(0, 1, 0, frame)
                .header
                .is_some_and(|header| header.kind == Kind::Hello)
        };
        let first = old.iter().find(hello).expect("a HELLO");
        let from = zone.turn;
        zone.own();
        zone.hosts[0].net.borrow_mut().inject(1, first);
        let taken = zone.until(1_000, "the session", |zone| zone.ready(0));
        println!(
            "OLD a HELLO two processes old inside the handshake: READY {} us behind the start",
            (zone.turn - from) * ROUND_US
        );
        assert!(taken < 1_000);
    });
}

/// The settings of an owner: two entries under one principal.
#[test]
fn outside_an_owner_refuses_two_clients_under_one_principal() {
    let twice = [PRINCIPALS[0]; 2];
    let refused = crate::net::auth::KeyRing::load(
        &twice,
        &entries()[..1],
        1,
        &mut EngineBudget::new(1 << 20),
    );
    assert!(refused.is_err());
    println!("RING {:?}", refused.err());
}

/// From the start of a process to its READY and its first hit, where the owner hears it from `deaf_us` on, and what
/// each request ends as that is submitted at the start.
#[test]
fn outside_rows_of_a_start() {
    for deaf_us in [0, 4_900, 10_000, 24_900, 60_000, 300_000, 1_000_000] {
        for len in [4_000, LEN] {
            zone(0x0B0C, 2, |zone| {
                zone.start(1);
                zone.until(1_000, "the session", |zone| zone.ready(1));
                let filled = zone.put(1, (1, 1), len, LONG_US);
                assert_eq!(zone.end(1, filled), Answer::Done);
                zone.hosts[0].gate = &[Kind::Hello];
                let from = zone.turn;
                zone.start(0);
                let early = [
                    zone.get(0, 1, LONG_US),
                    zone.purge(0, 2, 1, LONG_US),
                    zone.put(0, (3, 1), len, LONG_US),
                ];
                let ends = early.map(|id| zone.end(0, id));
                while zone.now() < from * ROUND_US + deaf_us {
                    zone.round();
                }
                zone.hosts[0].gate = &[];
                zone.until(100_000, "the session", |zone| zone.ready(0));
                let ready = (zone.turn - from) * ROUND_US;
                let get = zone.get(0, 1, LONG_US);
                assert_eq!(zone.end(0, get), Answer::Version(1));
                let hit = (zone.turn - from) * ROUND_US;
                println!(
                    "START deaf_us={deaf_us} len={len} at_the_start={ends:?} ready_us={ready} first_hit_us={hit}"
                );
            });
        }
    }
}

/// An orderly stop under two puts leaves the other process of the owner its gets: a get of a name that stands in the
/// cache is answered within 100 ms of the stop, beside four gets of the two names that were being filled.
#[test]
fn outside_a_stop_under_two_puts_leaves_the_other_process_its_gets() {
    zone(0x0B0D, 1, |zone| {
        zone.start(0);
        zone.start(1);
        zone.until(1_000, "both sessions", |zone| {
            zone.ready(0) && zone.ready(1)
        });
        let filled = zone.put(1, (3, 1), LEN, LONG_US);
        assert_eq!(zone.end(1, filled), Answer::Done);
        for name in [1, 2] {
            let _ = zone.put(0, (name, 1), LEN, LONG_US);
        }
        zone.until(100, "both grants", |zone| zone.hosts[0].offsets.len() >= 8);
        assert_eq!(zone.owner.put_occupancy().peers[0], 2, "premise: two puts");
        zone.stop(0, Stop::Order, Late::InTime);
        for name in [1, 1, 2, 2] {
            let _ = zone.get(1, name, LONG_US);
        }
        zone.rounds(5);
        let stands = zone.get(1, 3, LONG_US);
        let mut answered = None;
        for _ in 0..1_000 {
            zone.round();
            if answered.is_none() {
                answered = zone.take(1, stands).map(|terminal| answer(&terminal));
            }
        }
        assert_eq!(answered, Some(Answer::Version(1)), "100 ms behind the stop");
    });
}
