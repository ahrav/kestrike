use std::cell::RefCell;
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::super::gated::ops::{Deadlines, Limits, Retire, Stage, limits};
use super::cap::Capped;
use super::loads::{Answer, End, Flags, Planned};
use super::ops::Compare;
use super::ops::{Class, Op, Outcome, Request, content};
use super::owner::{CellRig, Cut};
use super::owners::{Gate, Gated, Offered, Part, Served, Words, label, phase, record, run, seated};
use super::peer::Form;
use super::shipped::{Behind, Device, Marks, Parts, Plan, Report, Seats, Sizes, life};
use super::sim::Sim;
use crate::bind::authority_tests::{Setup, owner_records, owner_setup};
use crate::bind::{DeviceKind, FreshRecords, Mappings, NvmeBinding, OwnerLock, identity_reach};
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::InstanceId;
use crate::failover::identity::Split;
use crate::failover::record::LocalRecord;
use crate::failover::records::{Reach, ShardRecord};
use crate::failover::report::Ended;
use crate::failover::restart::LocalSource;
use crate::host::fencer::Kept;
use crate::host::owner_body::{self, End as Frame, Entry, Held, Kept as Left, Owner, Step, Tenure};
use crate::host::owners::{Holding, Over, Start};
use crate::native::{ArenaRegistration, DeviceStopped, Environment, Watchdog, registration_tests};
use crate::net::link::{Faults, LinkEnd, Net, network};
use crate::net::owner_tests::packet_arena;
use crate::net::ownership::Shard;
use crate::net::{
    Caps, Client, ClientConfig, ClientMemory, ClientRequest, DatagramError, Datagrams,
    EndpointConfig, EndpointMemory, FetchConfig, KeyEntry, MAX_DATAGRAM, Outgoing, PacketLease,
    PacketPool, Received, Releases, ShardRoutes, UploadConfig,
};
use crate::storage::device::connect::{Compared, ConnectError, FreshAdmission, SingleConnected};
use crate::storage::device::sim::{Origin, SimDisk};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::store::sim::MemLog;
use crate::storage::store::{Client as Stored, Key};
use crate::storage::volume_fixture::facts_for;
use crate::storage::{
    AttachFacts, AttachShape, BootClock, BufferArena, CpuSet, EngineBudget, HeadSlots, QueueGrant,
    SpdkAttachError, SpdkConfig, Storage, Turn,
};

const OWNERS: u8 = 2;
const DRIVE: &str = "vol-0123456789abcde";
const SIZES: Sizes = Sizes {
    volume_bytes: 1 << 30,
    keys_max: 1024,
    object_bytes: 253_888,
    engine_bytes: crate::host::config::ENGINE_BYTES,
};
const CLASS: Class = Class {
    metadata: 0,
    body: 20_000,
};
const SEED: u64 = 0x6f39;
const SLOTS: u32 = 8;
const WINDOW: u32 = 4;
const BATCH: u32 = 8;
const SOURCES: u32 = 8;
const WAIT_US: u64 = 5_000_000;
const UNIT: usize = 4096;
const SERVED: u64 = 3;
const BOUND: Duration = Duration::from_secs(120);

fn facts(capacity: u64) -> Option<AttachFacts> {
    let (kind, shape) = crate::host::plan::planned_shape("nvme");
    let mut facts = facts_for(capacity, shape.buffer_bytes);
    facts.kind = kind;
    facts.identify.grant(QueueGrant {
        entries: 1024,
        commands: 1023,
        pairs: AttachShape::queue_pairs(kind),
    });
    Some(facts)
}

#[derive(Default)]
struct Counts {
    fills: AtomicU64,
    hits: AtomicU64,
    refused: AtomicU64,
    refused_as: Mutex<BTreeMap<String, u64>>,
    other: AtomicU64,
    others: Mutex<Vec<String>>,
    quiet: AtomicBool,
    idle: AtomicBool,
    read: AtomicU64,
    device_refused: AtomicU64,
}

struct Range {
    setup: Mutex<Setup>,
    state: PathBuf,
    name: String,
    store: Behind,
    marks: Marks,
    medium: Mutex<Option<Vec<u8>>>,
    budget: Mutex<Option<EngineBudget>>,
    lives: Mutex<Vec<Report>>,
    ends: Mutex<Vec<(Left, bool, bool, bool)>>,
    failed: Mutex<Option<String>>,
    counts: Arc<Counts>,
    began: AtomicU64,
    asked: AtomicBool,
}

struct Ground {
    drive: NvmeBinding,
    ranges: Vec<Range>,
    head: Mutex<Option<HeadSlots>>,
    words: Words,
}

fn ground() -> Ground {
    let sample = crate::bind::mappings_tests::sample(None);
    let drive = NvmeBinding {
        volume: DRIVE.to_owned(),
        kind: DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        capacity: 4 << 30,
        ..sample.nvme.clone().expect("the sample's entry")
    };
    let store = Behind::new(0);
    let range = |index: u8| {
        let split = Split::new(OWNERS, index).expect("the split");
        let name = split.name(DRIVE).expect("the range's name");
        let mut setup = owner_setup();
        let entry = NvmeBinding {
            volume: name.clone(),
            ..drive.clone()
        };
        let mappings = Mappings {
            nvme: Some(entry),
            ..sample.clone()
        };
        mappings.write(&setup.state.join("mappings")).unwrap();
        let issued = crate::failover::fresh::tests::local_record();
        let binding = crate::failover::record::Binding {
            volume: name.clone(),
            ..issued.binding().clone()
        };
        let exhid = issued.pair().exhid.bytes();
        let record = LocalRecord::fresh(binding, issued.pair().key, || Some(exhid)).unwrap();
        std::fs::remove_file(setup.state.join("authority")).unwrap();
        setup.lock.persist_local(&record).unwrap();
        let state = setup.state.clone();
        let beside = state
            .parent()
            .expect("the state directory's parent")
            .join("beside");
        let uid = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&state).unwrap());
        crate::bind::prepare_state_dir(&beside, uid).unwrap();
        setup.lock = OwnerLock::acquire(&beside).unwrap();
        Range {
            setup: Mutex::new(setup),
            marks: Marks::laid(&state).unwrap(),
            state,
            name,
            store: store.clone(),
            medium: Mutex::default(),
            budget: Mutex::default(),
            lives: Mutex::default(),
            ends: Mutex::default(),
            failed: Mutex::default(),
            counts: Arc::default(),
            began: AtomicU64::new(0),
            asked: AtomicBool::new(false),
        }
    };
    let ranges = (0..OWNERS).map(range).collect();
    Ground {
        drive,
        ranges,
        head: Mutex::default(),
        words: Words::new(usize::from(OWNERS)),
    }
}

struct Seat {
    head: Option<HeadSlots>,
}

struct Lender<'g> {
    ground: &'g Ground,
    closing: bool,
}

impl Holding for Lender<'_> {
    type Seat = Seat;

    fn lend(&mut self, range: usize) -> Option<Seat> {
        let head = *self.ground.head.lock().unwrap();
        (!self.closing).then_some(Seat {
            head: head.filter(|_| range > 0),
        })
    }

    fn waits(&self, range: usize) -> bool {
        let head = *self.ground.head.lock().unwrap();
        range > 0 && !matches!(head, Some(HeadSlots::Roots(..)))
    }

    fn turn(&mut self, _: u64) -> Turn {
        match self.closing {
            true => Turn::Stopped,
            false => Turn::Lending,
        }
    }

    fn close(&mut self, _: u64) {
        self.closing = true;
    }

    fn ended_proof(&mut self, _: usize) -> Option<DeviceStopped> {
        None
    }
}

struct Ranged<'x> {
    sim: Sim<'x>,
    lock: &'x OwnerLock,
    mapped: NvmeBinding,
    config: SpdkConfig,
    platform: &'x TestPlatform,
    head: Option<HeadSlots>,
    posts: Option<&'x Mutex<Option<HeadSlots>>>,
    units: u64,
    live: &'x AtomicBool,
    connects: u32,
    counts: Arc<Counts>,
}

impl Ranged<'_> {
    fn post(&mut self) {
        let Some(posts) = self.posts.filter(|_| self.live.load(Ordering::Acquire)) else {
            return;
        };
        let Some(facts) = facts(SIZES.volume_bytes) else {
            return;
        };
        let media = self.sim.media.borrow();
        let read = HeadSlots::read(&facts, self.units, |unit| {
            let at = usize::try_from(unit)
                .ok()
                .and_then(|unit| unit.checked_mul(UNIT));
            let bytes = at.and_then(|at| media.get(at..at.checked_add(UNIT)?));
            bytes.map(<[u8]>::to_vec).ok_or(())
        });
        if matches!(read, HeadSlots::Roots(..)) {
            *posts.lock().unwrap() = Some(read);
            self.posts = None;
        }
    }
}

impl<'a> Device<'a, TestPlatform> for Ranged<'_> {
    type Disk = Capped<SimDisk>;

    fn admit(&mut self, _: Reach) -> Result<FreshAdmission, SpdkAttachError> {
        let record = LocalSource::local(self.lock)
            .map_err(|_| SpdkAttachError::Authority(AdmissionError::Record))?;
        let authority = crate::bind::AttachAuthority::of(record, self.mapped.clone());
        Ok(FreshAdmission::of(authority, self.config))
    }

    fn connect(
        &mut self,
        kept: Kept,
        _: &'a BufferArena<TestPlatform>,
    ) -> SingleConnected<Capped<SimDisk>> {
        let unconnected = |refused| Err(ConnectError::Attach(SpdkAttachError::Authority(refused)));
        let pair = match &kept {
            Kept::Admission(admitted) => admitted.pair(),
            Kept::Built(_) => match LocalSource::local(self.lock) {
                Ok(record) => record.pair(),
                Err(_) => return unconnected(AdmissionError::Record),
            },
        };
        let Ok(capped) = self.sim.driver() else {
            return Err(ConnectError::Attach(SpdkAttachError::Connect));
        };
        let reach = identity_reach(self.mapped.kind, self.mapped.pci);
        let control = self.sim.control().expect("a started driver's control");
        control.state_single_reach(pair, reach);
        self.connects += 1;
        Ok((capped, pair, Compared::assumed()))
    }

    fn head(&self) -> Option<HeadSlots> {
        self.head
    }

    fn turn(&mut self, ticks_ns: u64) {
        self.sim.service();
        self.platform.ticks(&[Some(ticks_ns)]);
        self.post();
    }

    fn stop(&mut self, disk: Capped<SimDisk>) -> Result<(), Cut> {
        let refused = self
            .sim
            .control()
            .map_or(0, |control| control.refused(Origin::Model));
        (self.counts.device_refused).fetch_add(refused as u64, Ordering::AcqRel);
        self.sim.stop_driver(disk)
    }
}

struct Peer<'m> {
    client: Client<'m, LinkEnd<'m>>,
    net: Rc<RefCell<Net<'m>>>,
    limits: Limits,
    turns: u64,
    opened: bool,
    clock: Instant,
    flight: Option<(Request, Stage, u64)>,
    retiring: Vec<Retire>,
    next: u64,
    unread: Option<u64>,
    counts: Arc<Counts>,
}

impl Peer<'_> {
    fn asks(&mut self) -> Request {
        let (op, key) = match self.unread.take() {
            Some(key) => (Op::Get, key),
            None => {
                self.next += 1;
                (Op::Fill, self.next - 1)
            }
        };
        Request {
            op,
            key,
            version: 1,
            class: 0,
        }
    }

    fn turn(&mut self) {
        let now_us = u64::try_from(self.clock.elapsed().as_micros()).unwrap_or(u64::MAX);
        if !std::mem::replace(&mut self.opened, true) {
            self.client.session(now_us);
        }
        self.turns += 1;
        self.net.borrow_mut().advance(self.turns);
        let _ = Client::poll(&mut self.client, now_us);
        let client = &mut self.client;
        self.retiring.retain(|retire| !retire.retired(client));
        if self.client.observe().active.is_none() {
            return;
        }
        let (request, mut stage, end_us) = match self.flight.take() {
            Some(flight) => flight,
            None if self.counts.quiet.load(Ordering::Acquire) => {
                self.counts.idle.store(true, Ordering::Release);
                return;
            }
            None => {
                let request = self.asks();
                let shape = (std::slice::from_ref(&CLASS), self.limits);
                let Some(stage) = Stage::of(request, shape, SEED, now_us) else {
                    self.counts.other.fetch_add(1, Ordering::AcqRel);
                    return;
                };
                (request, stage, now_us.saturating_add(WAIT_US))
            }
        };
        let at = Deadlines { now_us, end_us };
        let step = Stage::step(&mut stage, &mut self.client, request, at, (0, 0));
        self.retiring.extend(step.retire);
        let counted = match (step.outcome, request.op) {
            (None, _) => {
                self.flight = Some((request, stage, end_us));
                return;
            }
            (Some(Outcome::Acked), Op::Fill) => {
                self.unread = Some(request.key);
                &self.counts.fills
            }
            (Some(Outcome::Hit), Op::Get) => {
                let want = content(SEED, request.key, request.version, CLASS.staged());
                match step.verified.is_some_and(|read| read.bytes == want) {
                    true => {
                        self.counts.read.store(request.key, Ordering::Release);
                        &self.counts.hits
                    }
                    false => &self.counts.other,
                }
            }
            (Some(Outcome::Refused), Op::Fill) => {
                let reason = step.refused_as.unwrap_or_else(|| "unstated".to_owned());
                let mut refused = self.counts.refused_as.lock().unwrap();
                *refused.entry(reason).or_default() += 1;
                &self.counts.refused
            }
            (Some(outcome), op) => {
                let mut others = self.counts.others.lock().unwrap();
                others.push(format!("{} {} {}", op.word(), request.key, outcome.word()));
                &self.counts.other
            }
        };
        counted.fetch_add(1, Ordering::AcqRel);
    }
}

struct Beside<'m> {
    end: LinkEnd<'m>,
    peer: Peer<'m>,
}

impl<'m> Datagrams<'m> for Beside<'m> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'m>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        self.peer.turn();
        self.end.receive(pool, into, meta)
    }

    fn rx_ring(&self) -> u32 {
        self.end.rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        self.end.rx_drawn()
    }

    fn reclaim(&mut self) {
        self.end.reclaim();
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'm>]) -> Result<usize, DatagramError> {
        self.end.send(batch)
    }
}

fn records<'l>(setup: &'l Setup, volume: &str) -> FreshRecords<'l> {
    let mut records = owner_records(setup);
    records.binding.volume = volume.to_owned();
    records
}

fn planned(ground: &Ground, owner: usize) -> Result<Plan, String> {
    let setup = ground.ranges[owner]
        .setup
        .lock()
        .map_err(|_| "the state directory")?;
    let local = owner_records(&setup);
    let instance = InstanceId::new(&local.binding.instance).ok_or("the fixture's instance")?;
    let seats = Seats {
        recovery: crate::host::plan::recovery_cpus()?.0,
        ..Seats::unplaced()
    };
    let placed = (setup.state.as_path(), instance);
    let index = u8::try_from(owner).map_err(|_| "the owner's index")?;
    Plan::of_owner(&SIZES, &ground.drive, placed, seats, 0, (OWNERS, index))
}

struct Shipped<'g> {
    ground: &'g Ground,
    serial: Mutex<()>,
}

impl Owner for Shipped<'_> {
    type Platform = TestPlatform;
    type Seat = Seat;
    type Place = ();
    type Env = Environment;
    type Client = ();
    type Returned<'l>
        = ()
    where
        Self: 'l;
    type Serial<'s>
        = MutexGuard<'s, ()>
    where
        Self: 's;
    type Refusal = String;

    fn place(&self, _: usize, _: Left) -> Result<(), String> {
        Ok(())
    }

    fn lock(&self, owner: usize) -> Result<OwnerLock, String> {
        OwnerLock::acquire(&self.ground.ranges[owner].state).map_err(|error| error.to_string())
    }

    fn storage(&self, owner: usize) -> Result<Storage<TestPlatform>, String> {
        planned(self.ground, owner)?.storage(TestPlatform::heap(4096))
    }

    fn env(&self) -> Environment {
        Environment::detached()
    }

    fn arena(&self, owner: usize) -> Result<BufferArena<TestPlatform>, String> {
        let plan = planned(self.ground, owner)?;
        let mut budget = plan.budget();
        let arena = plan.arena(TestPlatform::heap(4096), &mut budget)?;
        *self.ground.ranges[owner]
            .budget
            .lock()
            .map_err(|_| "the budget")? = Some(budget);
        Ok(arena)
    }

    fn serial(&self) -> MutexGuard<'_, ()> {
        self.serial.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn register<'a>(
        &self,
        _: usize,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        Ok(registration_tests::ready(env, arena))
    }

    fn tenure<'l>(&self, held: Held<'l, '_, '_, Self>) -> Tenure<(), ()> {
        let (ground, owner) = (self.ground, held.owner);
        let range = &ground.ranges[owner];
        let lived = one_life(ground, held);
        let asked = range.asked.swap(false, Ordering::AcqRel);
        let ended = match lived {
            Ok(report) => {
                let ended = label(&report, asked);
                range.lives.lock().unwrap().push(report);
                ended
            }
            Err(why) => {
                range.failed.lock().unwrap().get_or_insert(why);
                ground.words.stop.store(true, Ordering::Release);
                (Ended::Fault, false)
            }
        };
        Tenure {
            label: Some(ended.0),
            planned: ended.1,
            unpublished: None,
            client: None,
            returned: None,
            proof: None,
        }
    }

    fn watchdog(&self) -> Result<Watchdog, String> {
        Ok(registration_tests::watchdog())
    }

    fn room(&self, (): &mut (), _: Left) -> bool {
        true
    }

    fn refused(&self, owner: usize, step: Step, refusal: String) {
        let range = &self.ground.ranges[owner];
        let why = format!("{step:?}: {refusal}");
        range.failed.lock().unwrap().get_or_insert(why);
        self.ground.words.stop.store(true, Ordering::Release);
    }

    fn ended(&self, owner: usize, end: Frame) {
        let stated = (end.kept, end.undo.is_some(), end.unproven, end.unwound);
        self.ground.ranges[owner].ends.lock().unwrap().push(stated);
    }
}

fn one_life(ground: &Ground, held: Held<'_, '_, '_, Shipped<'_>>) -> Result<Report, String> {
    let (owner, incarnation, seat) = (held.owner, held.incarnation.get(), held.seat);
    let (storage, arena, lock) = (held.storage, held.arena, held.lock);
    let (range, control) = (&ground.ranges[owner], &ground.words.owners[owner]);
    control.live.store(false, Ordering::Release);
    ground.ranges[owner]
        .counts
        .quiet
        .store(false, Ordering::Release);
    ground.ranges[owner]
        .counts
        .idle
        .store(false, Ordering::Release);
    let lives = range.began.fetch_add(1, Ordering::AcqRel);
    let _supplied = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let plan = planned(ground, owner)?;
    let mut budget =
        (range.budget.lock().map_err(|_| "the budget")?.take()).ok_or("the arena's budget")?;
    let setup = range.setup.lock().map_err(|_| "the state directory")?;
    let local = FreshRecords {
        lock,
        ..records(&setup, &range.name)
    };
    let view = plan.view(arena)?;
    let fencing = BootClock::default();
    let mut spent = EngineBudget::new(1 << 26);
    let releases = Releases::new(SLOTS, &mut spent).map_err(|error| format!("{error:?}"))?;
    let packets = packet_arena(96, 16_384);
    let endpoint = EndpointConfig {
        peers: 1,
        request_slots: SLOTS,
        peer_requests: SLOTS,
        receive_reserve: BATCH,
        batch: BATCH,
    };
    let valid = (endpoint.validate::<ClientRequest>(packets.config()))
        .map_err(|error| format!("the peer's endpoint: {error:?}"))?;
    let EndpointMemory {
        receive: pool,
        requests,
        ..
    } = (valid.initialize(&packets, &mut spent)).map_err(|error| format!("{error:?}"))?;
    let sourcing = crate::storage::owner_fixture::arena(SOURCES);
    let sources = crate::net::sources(&sourcing, SOURCES, &mut spent)
        .map_err(|error| format!("the peer's sources: {error:?}"))?;
    let routes = ShardRoutes::new(NonZeroU32::MIN.saturating_add(7), &mut spent)
        .map_err(|error| format!("the peer's routes: {error:?}"))?;
    let wire = plan.wire(storage)?;
    let mut sim = Sim::new(arena, SIZES.volume_bytes);
    sim.facts = Some(facts);
    sim.depth = plan.product().depth();
    if let Some(bytes) = range.medium.lock().map_err(|_| "the medium")?.take() {
        *sim.media.borrow_mut() = bytes;
    }
    let media = Rc::clone(&sim.media);
    let device = RefCell::new(Ranged {
        sim,
        lock,
        mapped: plan.mapped().clone(),
        config: plan.product().spdk(),
        platform: &storage.platform,
        head: seat.head,
        posts: (owner == 0).then_some(&ground.head),
        units: plan.product().layout().units,
        live: &control.live,
        connects: 0,
        counts: Arc::clone(&range.counts),
    });
    let (near, owner_end, net) = network(64, MAX_DATAGRAM, 21, [Faults::default(); 2]);
    let config = ClientConfig {
        endpoint: wire.endpoint,
        principal: wire.peers[0].0,
        caps: Caps {
            slots: SLOTS,
            window: WINDOW,
        },
        fetch: FetchConfig {
            retry_us: 3_000,
            attempts: 30,
            window: WINDOW,
            boxes: 16,
        },
        upload: UploadConfig {
            retry_us: 3_000,
            attempts: 20,
        },
        bootstrap_retry_us: 20_000,
        bootstrap_attempts: 50,
        batch: BATCH,
    };
    let memory = ClientMemory {
        receive: &pool,
        releases: &releases,
        requests,
        sources,
        routes: Arc::new(routes),
    };
    let key = [KeyEntry {
        principal: wire.peers[0].0,
        key: &wire.peers[0].1,
    }];
    let client = Client::initialize(config, memory, near, &key, wire.epoch, &mut spent)
        .map_err(|refusal| format!("the peer's client: {:?}", refusal.error))?;
    let peer = Peer {
        client,
        net: Rc::clone(&net),
        limits: limits(std::slice::from_ref(&CLASS)),
        turns: 0,
        opened: false,
        clock: Instant::now(),
        flight: None,
        retiring: Vec::new(),
        next: lives.saturating_mul(1_000),
        unread: (lives > 0).then(|| range.counts.read.load(Ordering::Acquire)),
        counts: Arc::clone(&range.counts),
    };
    let beside = Beside {
        end: owner_end,
        peer,
    };
    let moved = || net.borrow().carried();
    let mut clocks = || Ok(ScriptedClock::trusted());
    let lived = life(Parts {
        plan: &plan,
        storage,
        arena,
        view: &view,
        fencing: &fencing,
        budget: &mut budget,
        device: &device,
        transport: beside,
        moved: &moved,
        store: range.store.clone(),
        marks: range.marks.clone(),
        local,
        clocks: &mut clocks,
        platform: TestPlatform::heap(4096),
        control,
        incarnation,
    });
    let report = lived.map(|life| life.report);
    *range.medium.lock().map_err(|_| "the medium")? =
        Some(std::mem::take(&mut *media.borrow_mut()));
    report
}

fn part(ground: &Ground, owner: usize) -> Part {
    let range = &ground.ranges[owner];
    let plan = planned(ground, owner).unwrap();
    let (product, shaped) = (plan.product(), plan.product().shaped());
    let storage = plan.storage(TestPlatform::heap(4096)).unwrap();
    let load = |count: &AtomicU64| count.load(Ordering::Acquire);
    Part {
        range: range.name.clone(),
        slice: product.spdk().slice,
        endpoint: plan.wire(&storage).unwrap().endpoint,
        plan: serde_json::json!({
            "gets": shaped.gets,
            "get_bytes": shaped.get_bytes,
            "puts": shaped.puts,
            "small_puts": shaped.small_puts,
        }),
        lives: range.lives.lock().unwrap().clone(),
        served: Served {
            fills: load(&range.counts.fills),
            hits: load(&range.counts.hits),
            refused: load(&range.counts.refused),
            other: load(&range.counts.other),
        },
        refused_as: range.counts.refused_as.lock().unwrap().clone(),
        device_refused: load(&range.counts.device_refused),
    }
}

#[test]
fn two_shipped_owners_under_the_loop_serve_the_product_s_client_and_one_stops_and_opens_warm_beside_the_other()
 {
    let ground = ground();
    let shipped = Shipped {
        ground: &ground,
        serial: Mutex::new(()),
    };
    let body = |start: Start<'_, Seat, Entry>| owner_body::body(&shipped, start);
    let hits = |owner: usize| ground.ranges[owner].counts.hits.load(Ordering::Acquire);
    let began = |owner: usize| ground.ranges[owner].began.load(Ordering::Acquire);
    let (clock, mut late) = (Instant::now(), false);
    let first = Shard::new(1).unwrap();
    let mut looks = Stored::open(ground.ranges[0].store.clone(), MemLog::default()).unwrap();
    let mut named = || {
        let read = looks.read::<ShardRecord>(Key::Shard(first));
        read.is_ok_and(|read| read.value().checkpoint.is_some())
    };
    let (mut told, mut back) = (None::<(u64, u64)>, None::<u64>);
    let quiet = |owners: &[usize]| {
        let mut all = true;
        for owner in owners {
            let counts = &ground.ranges[*owner].counts;
            counts.quiet.store(true, Ordering::Release);
            all &= counts.idle.load(Ordering::Acquire);
        }
        all
    };
    let mut script = || {
        if clock.elapsed() > BOUND {
            late = true;
            ground.words.stop.store(true, Ordering::Release);
        }
        match told {
            None if hits(0) >= SERVED && hits(1) >= SERVED && named() && quiet(&[0]) => {
                told = Some((hits(0), hits(1)));
                ground.ranges[0].asked.store(true, Ordering::Release);
                ground.words.owners[0].stop.store(true, Ordering::Release);
            }
            Some((first, _))
                if back.is_none()
                    && began(0) == 2
                    && hits(0) >= first + SERVED
                    && quiet(&[0, 1]) =>
            {
                back = Some(hits(1));
                ground.words.stop.store(true, Ordering::Release);
            }
            _ => {}
        }
    };
    let lender = Lender {
        ground: &ground,
        closing: false,
    };
    let ran = run(lender, &ground.words, &mut script, &body).unwrap();
    let over = ran.over;
    assert_eq!(ran.held, Vec::<usize>::new());
    let failed: Vec<_> = (ground.ranges.iter())
        .map(|range| range.failed.lock().unwrap().clone())
        .collect();
    assert_eq!(failed, [None, None], "a life that did not run");
    let clean = (Left::default(), false, false, false);
    let ends: Vec<_> = (ground.ranges.iter())
        .map(|range| range.ends.lock().unwrap().clone())
        .collect();
    assert_eq!(
        ends,
        [vec![clean, clean], vec![clean]],
        "each frame ends with nothing kept, its registration undone, and no unwind"
    );
    assert!(
        !late,
        "the owners served within the bound: {told:?} {back:?}"
    );
    assert_eq!(over, Over::Requested);
    let parts = [part(&ground, 0), part(&ground, 1)];
    let opened = |part: &Part| -> Vec<(&str, bool)> {
        let lives = part.lives.iter();
        lives
            .map(|life| (life.start, life.closed_cleanly))
            .collect()
    };
    assert_eq!(
        opened(&parts[0]),
        [("fresh", true), ("warm", true)],
        "{:?}",
        parts[0].lives
    );
    assert_eq!(opened(&parts[1]), [("fresh", true)], "{:?}", parts[1].lives);
    let (told, back) = (told.unwrap(), back.unwrap());
    assert!(
        back > told.1,
        "the sibling served hits while the first owner stopped and opened again: {told:?} to {back}"
    );
    let others: Vec<_> = (ground.ranges.iter())
        .map(|range| range.counts.others.lock().unwrap().clone())
        .collect();
    assert_eq!(
        others,
        [Vec::<String>::new(), Vec::new()],
        "a send ends stored, refused by its owner or as a hit of its bytes"
    );
    let record = record(over, "apart", &parts, (None, &[])).unwrap();
    let names: Vec<_> = (record["owners"].as_array().unwrap().iter())
        .map(|owner| owner["range"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["vol-0123456789abcde20", "vol-0123456789abcde21"]);
    let kind = AttachShape::facts(DeviceKind::Nvme).bodies_out.unwrap();
    for owner in record["owners"].as_array().unwrap() {
        assert_eq!(
            owner["plan"]["get_bytes"],
            kind / u64::from(OWNERS),
            "{owner}"
        );
        assert_eq!(owner["length"], 2_u64 << 30, "{owner}");
    }
    assert_eq!(record["owners"][1]["base"], 2_u64 << 30);
    assert_eq!(record["owners_count"], 2);
    let unplaced = (&record["seats"], &record["phases"]);
    assert_eq!(unplaced, (&serde_json::Value::Null, &serde_json::json!([])));
    assert_eq!(record["selected"], true);
    assert_eq!(record["closed_cleanly"], true);
    let fills: u64 = parts.iter().map(|part| part.served.fills).sum();
    let hits: u64 = parts.iter().map(|part| part.served.hits).sum();
    assert_eq!(record["sum"]["fills"], fills);
    assert_eq!(record["sum"]["hits"], hits);
    assert!(parts[0].served.hits >= 2 * SERVED && parts[1].served.hits > SERVED);
    println!("{}", serde_json::to_string_pretty(&record).unwrap());
}

const TURN_PARTS: [&str; 14] = [
    "poll",
    "poll_storage",
    "poll_terminals",
    "maintain",
    "service_disk",
    "service_fills",
    "receive_fill",
    "publish_fill",
    "begin_fill",
    "flush_writes",
    "ring",
    "begin_write_turn",
    "certify",
    "step",
];

fn turned(source: &str) -> Vec<String> {
    let mut found: Vec<String> = (TURN_PARTS.iter())
        .filter(|name| source.contains(&format!(".{name}(")))
        .map(|name| (*name).to_owned())
        .collect();
    let duties = ["Duties", "step"].join("::");
    if source.contains(&duties) {
        found.push(duties);
    }
    found
}

#[test]
fn the_cell_s_files_of_several_owners_call_no_part_of_an_owner_s_turn() {
    for source in [include_str!("owners.rs"), include_str!("owners_tests.rs")] {
        assert_eq!(turned(source), Vec::<String>::new());
    }
    let planted = ["owner", "poll(now);\nduties", "step(now)"].join(".");
    assert_eq!(turned(&planted), ["poll", "step"]);
}

fn asked(op: Op, at: u64) -> Planned {
    Planned {
        at,
        class: 0,
        op,
        key: [0; 32],
        body: (0, 0),
        compare: Compare::Whole,
        behind: false,
        laid: false,
    }
}

fn answered(sent: u64, end: u64, end_kind: End) -> Answer {
    Answer {
        sent,
        first_data: 0,
        end,
        own: 0,
        copied: false,
        end_kind,
    }
}

fn offered<'p>(begin: u64, sends: &'p [Planned], answers: &'p [Answer]) -> Offered<'p> {
    Offered {
        begin,
        late_ns: super::counted::late_ns(DeviceKind::Nvme),
        lead: 0,
        sends,
        answers,
    }
}

#[test]
fn a_phase_s_sum_counts_each_owner_s_ends_inside_the_window_that_all_share() {
    let gets = [asked(Op::Get, 0); 4];
    let hit = |sent, end| answered(sent, end, End::Hit);
    let first = [
        hit(1_000, 2_000),
        hit(2_000, 4_000),
        hit(4_000, 7_000),
        hit(7_000, 11_000),
    ];
    let second = [
        hit(3_000, 5_000),
        hit(5_000, 6_000),
        hit(6_000, 9_000),
        hit(9_000, 10_000),
    ];
    let owners = [offered(0, &gets, &first), offered(0, &gets, &second)];
    let stated = phase("hits", false, &owners).unwrap();
    assert_eq!(
        stated["window"],
        serde_json::json!({"begin_ns": 3_000, "end_ns": 10_000})
    );
    let figure = |count: u64, per_second: u64, p50: u64| {
        serde_json::json!({
            "count": count, "per_second": per_second,
            "p50_ns": p50, "p90_ns": 3_000, "p99_ns": 3_000, "refused": 0, "late": 0,
        })
    };
    let hits = &stated["hits"];
    assert_eq!(hits["owners"][0], figure(2, 285_714, 2_000));
    assert_eq!(hits["owners"][1], figure(4, 571_428, 1_000));
    assert_eq!(
        hits["sum"],
        figure(6, 857_142, 2_000),
        "eight ends, six of them inside the window"
    );
    let least = serde_json::json!({"owner": 0, "per_second": 285_714, "p99_ns": 3_000});
    assert_eq!(hits["least"], least);
    assert_eq!(stated["fills"]["sum"]["count"], 0);
}

#[test]
fn a_paced_phase_times_a_send_from_its_planned_instant_and_a_refused_fill_is_no_end() {
    let sends = [asked(Op::Fill, 0), asked(Op::Fill, 2_000)];
    let stored = |sent, end| answered(sent, end, End::Stored);
    let first = [stored(2_400, 2_500), stored(3_000, 6_000)];
    let second = [
        stored(2_000, 3_000),
        answered(4_000, 5_000, End::Refused(9)),
    ];
    let owners = [
        offered(1_000, &sends, &first),
        offered(2_000, &sends, &second),
    ];
    let stated = phase("fills", true, &owners).unwrap();
    assert_eq!(
        stated["window"],
        serde_json::json!({"begin_ns": 2_000, "end_ns": 5_000})
    );
    let fills = &stated["fills"];
    let counts = |of: &serde_json::Value| (of["count"].clone(), of["per_second"].clone());
    assert_eq!(counts(&fills["owners"][0]), (1.into(), 333_333.into()));
    assert_eq!(counts(&fills["owners"][1]), (1.into(), 333_333.into()));
    assert_eq!(
        fills["owners"][0]["p99_ns"], 1_500,
        "2,500 less the planned 1,000"
    );
    assert_eq!(fills["sum"]["count"], 2);
    assert_eq!(fills["sum"]["p99_ns"], 1_500);
    let fell = |of: &serde_json::Value| (of["refused"].clone(), of["late"].clone());
    assert_eq!(
        fell(&fills["owners"][0]),
        (0.into(), 1.into()),
        "handed over 1,400 ns behind its instant"
    );
    assert_eq!(fell(&fills["owners"][1]), (1.into(), 0.into()));
    assert_eq!(fell(&fills["sum"]), (1.into(), 1.into()));
}

#[test]
fn a_phase_whose_owners_share_no_window_or_answer_a_part_of_their_sends_gives_no_sum() {
    let gets = [asked(Op::Get, 0); 2];
    let hit = |sent, end| answered(sent, end, End::Hit);
    let early = [hit(1_000, 2_000), hit(2_000, 3_000)];
    let late = [hit(3_000, 4_000), hit(4_000, 5_000)];
    let apart = [offered(0, &gets, &early), offered(0, &gets, &late)];
    let refused = phase("hits", false, &apart).unwrap_err();
    assert_eq!(refused, "hits: the owners share no window");
    let short = [offered(0, &gets, &early), offered(0, &gets, &late[..1])];
    let refused = phase("hits", false, &short).unwrap_err();
    assert_eq!(refused, "hits: owner 1 holds 1 answers to 2 sends");
}

fn placed(
    ground: &Ground,
    owners: u8,
    index: u8,
    turn: u32,
    threads: (&[usize], &[usize]),
) -> Plan {
    let setup = ground.ranges[0].setup.lock().unwrap();
    let local = owner_records(&setup);
    let instance = InstanceId::new(&local.binding.instance).unwrap();
    let seats = Seats {
        owner: Some(turn),
        recovery: CpuSet::from_cpus(threads.0).unwrap(),
        node: Some(0),
        peers: threads.1.to_vec(),
        form: Form::Laid,
    };
    let at = (setup.state.as_path(), instance);
    Plan::of_owner(&SIZES, &ground.drive, at, seats, 0, (owners, index)).unwrap()
}

#[test]
fn the_seats_of_two_and_of_four_owners_of_a_drive_are_stated_by_role_with_one_processor_for_the_custody()
 {
    let ground = ground();
    let two = [
        placed(&ground, 2, 0, 4, (&[5, 6, 7, 8, 9], &[10, 11])),
        placed(&ground, 2, 1, 12, (&[13, 14, 15, 16, 17], &[18, 19])),
    ];
    let stated = seated(&two.iter().collect::<Vec<_>>(), 20).unwrap();
    let owner = |turn: u32, lane: &[usize], checks: [usize; 2], peers: &[usize]| serde_json::json!({"turn": turn, "lane": lane, "checks": checks, "peers": peers, "node": 0});
    let eight = serde_json::json!({
        "custody": 20,
        "processors": 17,
        "owners": [
            owner(4, &[5, 6, 7], [8, 9], &[10, 11]),
            owner(12, &[13, 14, 15], [16, 17], &[18, 19]),
        ],
    });
    assert_eq!(stated, eight);
    let four: Vec<Plan> = (0..4_u8)
        .map(|index| {
            let first = 4 + 5 * usize::from(index);
            let lane = [first + 1, first + 2, first + 3];
            placed(&ground, 4, index, first as u32, (&lane, &[first + 4]))
        })
        .collect();
    let stated = seated(&four.iter().collect::<Vec<_>>(), 24).unwrap();
    let five = serde_json::json!({
        "custody": 24,
        "processors": 21,
        "owners": [
            owner(4, &[5], [6, 7], &[8]),
            owner(9, &[10], [11, 12], &[13]),
            owner(14, &[15], [16, 17], &[18]),
            owner(19, &[20], [21, 22], &[23]),
        ],
    });
    assert_eq!(stated, five);
    let both = two.iter().collect::<Vec<_>>();
    assert_eq!(
        seated(&both, 12).unwrap_err(),
        "processor 12 is named for the custody thread and for the turn of owner 1"
    );
    assert_eq!(
        seated(&both, 128).unwrap_err(),
        "the custody thread stands on processor 128, and the environment's core lies below 128"
    );
    let high = [placed(&ground, 2, 0, 128, (&[5, 6, 7], &[10]))];
    assert_eq!(
        seated(&high.iter().collect::<Vec<_>>(), 20).unwrap_err(),
        "owner 0 names no turn below processor 128"
    );
}

struct Told<'g> {
    gate: &'g Gate,
    at: Mutex<Vec<(u32, Vec<u32>)>>,
    stopped: AtomicBool,
}

impl<'g> Told<'g> {
    fn under(gate: &'g Gate) -> Self {
        Self {
            gate,
            at: Mutex::default(),
            stopped: AtomicBool::new(false),
        }
    }
}

impl Flags for Told<'_> {
    fn live(&self) -> bool {
        true
    }

    fn phase(&self, index: u32) {
        self.at.lock().unwrap().push((index, self.gate.said()));
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }
}

#[test]
fn the_gate_holds_an_owner_at_a_phase_s_word_until_every_owner_said_it() {
    let gate = Gate::new(2, Duration::from_secs(600));
    assert!(!gate.passes(0, 1, false), "the sibling said no word");
    assert!(gate.passes(1, 1, false));
    assert!(gate.passes(0, 1, false));
    assert!(
        !gate.passes(1, 2, false),
        "the sibling stands at the first word"
    );
    assert_eq!((gate.said(), gate.short()), (vec![1, 2], None));
    let gate = Gate::new(2, Duration::from_secs(600));
    let told = [Told::under(&gate), Told::under(&gate)];
    let gated = |owner: usize| Gated {
        gate: &gate,
        owner,
        flags: &told[owner],
    };
    std::thread::scope(|scope| {
        for owner in 0..2 {
            scope.spawn(move || {
                let flags = gated(owner);
                for index in 1..=3 {
                    flags.phase(index);
                    flags.phase(0);
                }
                flags.stop();
            });
        }
    });
    for (owner, told) in told.iter().enumerate() {
        let at = told.at.lock().unwrap().clone();
        let words: Vec<u32> = at.iter().map(|(index, _)| *index).collect();
        assert_eq!(words, [1, 0, 2, 0, 3, 0], "owner {owner}");
        let behind = |(index, said): &&(u32, Vec<u32>)| said.iter().any(|said| said < index);
        assert_eq!(
            at.iter().find(behind),
            None,
            "owner {owner} began a phase ahead of a sibling"
        );
        assert!(told.stopped.load(Ordering::Acquire));
    }
    assert_eq!(gate.short(), None);
}

#[test]
fn an_owner_that_ended_short_or_stays_out_past_the_wait_frees_its_sibling_and_is_named() {
    let gate = Gate::new(2, Duration::from_secs(600));
    let told = [Told::under(&gate), Told::under(&gate)];
    let gated = |owner: usize| Gated {
        gate: &gate,
        owner,
        flags: &told[owner],
    };
    assert!(!gate.passes(0, 1, false));
    assert!(gate.passes(1, 1, false));
    gated(1).stop();
    gated(0).phase(2);
    assert_eq!(
        gate.short(),
        Some(1),
        "the owner that stopped at the first word"
    );
    assert_eq!(told[0].at.lock().unwrap().last(), Some(&(2, vec![2, 1])));
    let gate = Gate::new(2, Duration::ZERO);
    let alone = Told::under(&gate);
    let flags = Gated {
        gate: &gate,
        owner: 1,
        flags: &alone,
    };
    flags.phase(1);
    assert_eq!(
        gate.short(),
        Some(0),
        "the owner that said no word within the wait"
    );
}
