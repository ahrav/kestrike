use std::cell::{Cell, RefCell};
use std::num::{NonZeroU16, NonZeroU32};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::owner::Cut;
use crate::bind::{FreshRecords, NvmeBinding, identity_reach};
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use crate::failover::fresh::Refusals;
use crate::failover::identity::Key as AttachKey;
use crate::failover::poll::Holder;
use crate::failover::reconcile::{ReconcileError, Reconciler, StandbyGate};
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    Ancestry, ERA, EXECUTION, Execution, Host, Namespace, Reach, ShardRecord, VolumeId,
    VolumeRecord,
};
use crate::failover::report::RecoveryStatus;
use crate::host::config::{Client as Peer, Config};
use crate::host::duties::Periods;
use crate::host::fencer::{Admit, Admitted, Kept};
use crate::host::incarnation::{
    Announce, Composition, Device as Fenced, Ending, Held, Opening, Single, Stopped,
};
use crate::host::lane::Plane;
use crate::host::link::{Incarnation, Link};
use crate::host::plan::{Hosted, INTERVALS, Plan as Product};
use crate::host::recover::Role;
use crate::host::serve::{Attachment, Endpoint};
use crate::host::time_namespace::Source;
use crate::host::{Duties, Exit, HostGate, Lane, incarnate};
use crate::net::ownership::{Shard, ShardGeneration};
use crate::net::{Datagrams, KeyEntry, Keys, Owner, OwnerConfig, PacketPool};
use crate::storage::device::connect::{FreshAdmission, SingleConnected};
use crate::storage::page_coverage::page_len;
use crate::storage::store::sim::SimStore;
use crate::storage::store::{
    Client, Item, Key, Outcome, Store, Unavailable, Watermark, WatermarkLog, Write,
};
use crate::storage::{
    BootClock, BufferArena, CpuSet, Disk, EngineBudget, HeadSlots, PhysicalClock, Platform,
    PoolKind, ServingClock, SpdkAttachError, Storage,
};

pub(super) const OWNER_CODE: &str = "of the product";
pub(super) const LEFT_OUT: &str = "left out";
pub(super) const STORE_MS: u64 = 20;
const SHARD: u32 = 1;
const HOST: u64 = 1;
const PATIENCE_US: u64 = 30_000_000;
const TRIES: NonZeroU32 = NonZeroU32::new(3).unwrap();
const PORTS: (u16, u16) = (4000, 4100);
const LINES: usize = 64;

#[derive(Clone)]
pub(super) struct Behind {
    store: Arc<Mutex<SimStore>>,
    ms: u64,
}

impl Behind {
    pub(super) fn new(ms: u64) -> Self {
        Self {
            store: Arc::new(Mutex::new(SimStore::new())),
            ms,
        }
    }

    fn answered<T>(&self, call: impl FnOnce(&mut SimStore) -> T) -> T {
        std::thread::sleep(Duration::from_millis(self.ms));
        call(&mut self.store.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Store for Behind {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.answered(|store| store.read(key))
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        self.answered(|store| keys.iter().map(|key| store.read(key)).collect())
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.answered(|store| store.write(key, write))
    }

    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        self.answered(|store| {
            (writes.iter())
                .map(|(key, write)| store.write(key, write))
                .collect()
        })
    }

    fn namespace(&self) -> Namespace {
        (self.store.lock().unwrap_or_else(PoisonError::into_inner)).namespace()
    }
}

#[derive(Clone, Default)]
pub(super) struct Marks(Arc<Mutex<Watermark>>);

impl WatermarkLog for Marks {
    fn load(&self) -> std::io::Result<Watermark> {
        Ok((self.0.lock().unwrap_or_else(PoisonError::into_inner)).clone())
    }

    fn record(&mut self, mark: &Watermark) -> std::io::Result<()> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = mark.clone();
        Ok(())
    }
}

pub(super) struct Listing {
    volume: VolumeId,
    attachment: InstanceId,
}

impl ControlPlane for Listing {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        if *volume != self.volume {
            return Err(Unlisted);
        }
        Ok(vec![self.attachment.as_str().to_owned()])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Sizes {
    pub volume_bytes: u64,
    pub keys_max: u64,
    pub object_bytes: u64,
    pub engine_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Seats {
    pub owner: Option<u32>,
    pub recovery: CpuSet,
    pub node: Option<u32>,
    pub peers: Vec<usize>,
}

impl Seats {
    pub(super) fn unplaced() -> Self {
        Self {
            owner: None,
            recovery: CpuSet::empty(),
            node: None,
            peers: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Wire {
    pub endpoint: u32,
    pub peers: [(u32, [u8; 32]); 2],
    pub epoch: u32,
    pub config: OwnerConfig,
}

pub(super) const PRINCIPALS: [u32; 2] = [1, 2];

fn peer_key(principal: u32) -> [u8; 32] {
    std::array::from_fn(|at| (at as u8).wrapping_mul(31) ^ (principal as u8) ^ 0xa5)
}

pub(super) struct Plan {
    product: Product,
    config: Config,
    mapped: NvmeBinding,
    seats: Seats,
    store_ms: u64,
    shard: u32,
}

impl Plan {
    pub(super) fn of(
        sizes: &Sizes,
        mapped: &NvmeBinding,
        placed: (&std::path::Path, InstanceId),
        seats: Seats,
        store_ms: u64,
    ) -> Result<Self, String> {
        let whole = (crate::host::config::OWNERS, 0);
        Self::of_owner(sizes, mapped, placed, seats, store_ms, whole)
    }

    pub(super) fn of_owner(
        sizes: &Sizes,
        drive: &NvmeBinding,
        (state, instance): (&std::path::Path, InstanceId),
        seats: Seats,
        store_ms: u64,
        (owners, index): (u8, u8),
    ) -> Result<Self, String> {
        use crate::failover::bounds::Bounds;
        use crate::host::config::RESERVATION_COMMANDS;
        use crate::storage::ReservationLimits;
        let limits = ReservationLimits::new(8, RESERVATION_COMMANDS, 100_000, 200_000)
            .map_err(|refusal| format!("reservation limits: {refusal:?}"))?;
        let bounds = Bounds::new(8, 3, 10_000_000, 100_000, 90_000, 1_000)
            .map_err(|refusal| format!("bounds: {refusal:?}"))?;
        let call = store_ms.saturating_mul(1_000).saturating_add(5_000);
        let periods = Periods::new(&bounds, 150_000, 1_000_000, (call, call))
            .map_err(|refusal| format!("periods: {refusal:?}"))?;
        let address = |last: u8| {
            std::net::SocketAddrV4::new(std::net::Ipv4Addr::new(10, 0, 0, last), PORTS.1)
        };
        let config = Config {
            state: state.to_owned(),
            keys: state.join("cell.keys"),
            endpoint: 0,
            port: PORTS.0,
            clients: vec![
                Peer {
                    principal: PRINCIPALS[0],
                    address: address(2),
                },
                Peer {
                    principal: PRINCIPALS[1],
                    address: address(3),
                },
            ],
            put: PRINCIPALS.to_vec(),
            hugepages: std::path::PathBuf::from("/dev/hugepages"),
            no_iommu: super::device::no_iommu_allowed(),
            limits,
            bounds,
            clock_error_us: 1_000,
            periods,
            volume_bytes: sizes.volume_bytes,
            keys_max: sizes.keys_max,
            object_bytes: sizes.object_bytes,
            engine_bytes: sizes.engine_bytes,
            volume_iops: None,
            volume_bytes_per_sec: None,
            owners,
            attachment: instance,
        };
        let product = Product::of_owner(&config, seats.recovery, Some(drive), index)
            .map_err(|refused| format!("the product's plan: {refused}"))?;
        let product = match seats.owner {
            Some(_) => product.seated(seats.recovery, seats.node)?,
            None => product,
        };
        let config = config.owner(index).ok_or("the owner's index")?;
        let range = product.range().and_then(|range| range.name(&drive.volume));
        let mapped = NvmeBinding {
            volume: range.unwrap_or_else(|| drive.volume.clone()),
            ..drive.clone()
        };
        Ok(Self {
            product,
            config,
            mapped,
            seats,
            store_ms,
            shard: SHARD + u32::from(index),
        })
    }

    pub(super) fn product(&self) -> &Product {
        &self.product
    }

    pub(super) fn mapped(&self) -> &NvmeBinding {
        &self.mapped
    }

    pub(super) fn seats(&self) -> &Seats {
        &self.seats
    }

    pub(super) fn store_ms(&self) -> u64 {
        self.store_ms
    }

    pub(super) fn reach(&self) -> Reach {
        identity_reach(self.mapped.kind, self.mapped.pci)
    }

    pub(super) fn storage<P: Platform>(&self, platform: P) -> Result<Storage<P>, String> {
        self.product.storage(platform)
    }

    pub(super) fn budget(&self) -> EngineBudget {
        EngineBudget::new(self.product.allowance())
    }

    pub(super) fn arena<P: Platform>(
        &self,
        platform: P,
        budget: &mut EngineBudget,
    ) -> Result<BufferArena<P>, String> {
        let dataplane = self.product.dataplane();
        let arena = (dataplane.arena.validate()).map_err(|error| format!("arena: {error:?}"))?;
        BufferArena::initialize(&arena, platform, budget)
            .map_err(|failure| format!("arena: {:?}", failure.error))
    }

    pub(super) fn view<'a, P: Platform>(
        &self,
        arena: &'a BufferArena<P>,
    ) -> Result<PacketPool<'a>, String> {
        let reserve = self.product.dataplane().reserve;
        PacketPool::new(arena, PoolKind::PacketReceive, reserve)
            .map_err(|error| format!("receive view: {error:?}"))
    }

    pub(super) fn batch(&self) -> usize {
        self.product.dataplane().batch
    }

    pub(super) fn rx_ring(&self) -> u32 {
        let dataplane = self.product.dataplane();
        let batch = u32::try_from(dataplane.batch).unwrap_or(u32::MAX);
        dataplane.reserve.saturating_sub(batch)
    }

    pub(super) fn wire<P: Platform>(&self, storage: &Storage<P>) -> Result<Wire, String> {
        Ok(Wire {
            endpoint: self.config.endpoint,
            peers: PRINCIPALS.map(|principal| (principal, peer_key(principal))),
            epoch: 1,
            config: self.product.owner(storage)?,
        })
    }
}

#[derive(Debug, Default)]
pub(super) struct Control {
    pub live: AtomicBool,
    pub stop: AtomicBool,
    pub kill: AtomicBool,
    pub phase: AtomicU32,
}

pub(super) trait Device<'a, P: Platform> {
    type Disk: Disk;

    fn admit(&mut self, reach: Reach) -> Result<FreshAdmission, SpdkAttachError>;

    fn connect(&mut self, kept: Kept, arena: &'a BufferArena<P>) -> SingleConnected<Self::Disk>;

    fn head(&self) -> Option<HeadSlots> {
        None
    }

    fn turn(&mut self, _ticks_ns: u64) {}

    fn stop(&mut self, disk: Self::Disk) -> Result<(), Cut>;

    fn contain<T>(&mut self, held: T) {
        std::mem::forget(held);
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub(super) struct Work {
    pub turns: u64,
    pub worked: u64,
    pub busy_ns: u64,
    pub own_ns: u64,
    pub wall_ns: u64,
}

impl Work {
    pub(super) fn generator_ppm(&self) -> u64 {
        let whole = self.busy_ns.saturating_add(self.own_ns).max(1);
        (u128::from(self.own_ns) * 1_000_000 / u128::from(whole)) as u64
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub(super) struct Report {
    pub owner_code: &'static str,
    pub card: &'static str,
    pub network: &'static str,
    pub store_ms: u64,
    pub start: &'static str,
    pub live_us: Option<u64>,
    pub closed_cleanly: bool,
    pub ended_by: String,
    pub stopped: Result<(), String>,
    pub plan: serde_json::Value,
    pub ran: serde_json::Value,
    pub selected: bool,
    pub work: Work,
    pub generator_ppm: u64,
    pub totals: serde_json::Value,
    pub duties: String,
    pub lines: Vec<String>,
}

pub(super) struct Life<T> {
    pub report: Report,
    pub transport: Option<T>,
}

#[derive(Default)]
struct Lines(Vec<String>);

impl std::io::Write for Lines {
    fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
        if self.0.len() >= LINES {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        self.0
            .push(String::from_utf8_lossy(line).trim_end().to_owned());
        Ok(line.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn counts(config: &OwnerConfig, body_checkers: usize, queue_pairs: u32) -> serde_json::Value {
    serde_json::json!({
        "request_slots": config.request_slots,
        "peer_requests": config.peer_requests,
        "peer_put_reserve": config.peer_put_reserve,
        "puts": config.put.puts,
        "peer_puts": config.put.peer_puts,
        "peer_small_puts": config.put.peer_small_puts,
        "window": config.caps.window,
        "batch": config.batch,
        "maintain_work": config.maintain_work,
        "body_checkers": body_checkers,
        "queue_pairs": queue_pairs,
    })
}

pub(super) struct Parts<'p, 's, 'a, 'm, 'l, P: Platform, V, T> {
    pub plan: &'p Plan,
    pub storage: &'s Storage<P>,
    pub arena: &'a BufferArena<P>,
    pub view: &'m PacketPool<'a>,
    pub fencing: &'a dyn ServingClock,
    pub budget: &'p mut EngineBudget,
    pub device: &'a RefCell<V>,
    pub transport: T,
    pub moved: &'p dyn Fn() -> u64,
    pub store: Behind,
    pub marks: Marks,
    pub local: FreshRecords<'l>,
    pub clocks: &'p mut dyn FnMut() -> Result<Box<dyn PhysicalClock>, String>,
    pub platform: P,
    pub control: &'p Control,
    pub incarnation: u64,
}

fn monotonic_ns() -> u64 {
    crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC).unwrap_or(0)
}

fn seeded(plan: &Plan, (store, marks): (&Behind, &Marks), holder: &Holder) -> Result<(), String> {
    let shard = Shard::new(plan.shard).ok_or("the shard")?;
    let unopened = |error: std::io::Error| format!("the store's client: {error}");
    let mut client = Client::open(store.clone(), marks.clone()).map_err(unopened)?;
    match client.read::<ShardRecord>(Key::Shard(shard)) {
        Ok(_) => return Ok(()),
        Err(crate::storage::store::StoreError::Absent) => {}
        Err(error) => return Err(format!("the shard record: {error:?}")),
    }
    let page_cap = u32::try_from(page_len(INTERVALS))
        .ok()
        .and_then(NonZeroU32::new);
    let reach = plan.reach();
    let record = ShardRecord {
        shard,
        generation: ShardGeneration::new(1).ok_or("generation 1")?,
        active: holder.volume,
        owner: holder.host,
        attempts: 0,
        spare: None,
        checkpoint: None,
        cut: 0,
        pages: NonZeroU16::MIN,
        page_cap: page_cap.ok_or("the page's cap")?,
        namespace: store.namespace(),
        ancestry: Ancestry::default(),
        standby: None,
        reach,
        label: None,
        binding: None,
    };
    let named = (reach != Reach::Shared).then_some(holder.instance);
    let created = Reconciler::new(client).create_first(record, plan.product.layout(), ERA, named);
    match created {
        Ok(_) => Ok(()),
        Err(ReconcileError::Store(error)) => Err(format!("the seed: {error:?}")),
        Err(_) => Err("the seed: the reconciler refused the first records".to_owned()),
    }
}

pub(super) fn life<'s, 'a, 'm, 'l, P, V, T>(
    parts: Parts<'_, 's, 'a, 'm, 'l, P, V, T>,
) -> Result<Life<T>, String>
where
    P: Platform + 'static,
    V: Device<'a, P> + 'a,
    T: Datagrams<'a>,
{
    let Parts {
        plan,
        storage,
        arena,
        view,
        fencing,
        budget,
        device,
        transport,
        moved,
        store,
        marks,
        mut local,
        clocks,
        platform,
        control,
        incarnation,
    } = parts;
    let (gate, standby) = (HostGate::serving(), StandbyGate::qualified());
    let (product, mapped) = (plan.product(), plan.mapped());
    let volume = VolumeId::new(&mapped.volume).ok_or("the volume's ID names no record")?;
    let holder = Holder {
        volume,
        host: Host::new(HOST).ok_or("the host")?,
        instance: plan.config.attachment,
    };
    seeded(plan, (&store, &marks), &holder)?;
    let shard = Shard::new(plan.shard).ok_or("the shard")?;
    let unopened = |error: std::io::Error| format!("the store's client: {error}");
    let mut client = Client::open(store.clone(), marks.clone()).map_err(unopened)?;
    let head = device.borrow().head();
    let inputs = match head {
        Some(slots) => {
            let places = (storage, mapped);
            crate::host::ranges::inputs(product, &mut client, (shard, holder), places, slots)?
        }
        None => product.inputs(shard, holder, (storage, Some(mapped))),
    };
    let inputs = inputs.ok_or("the reservation limits and the bounds disagree")?;
    let caps = product.owner(storage)?;
    let keyed = PRINCIPALS.map(peer_key);
    let entries: Vec<KeyEntry<'_>> = (PRINCIPALS.iter().zip(&keyed))
        .map(|(&principal, key)| KeyEntry { principal, key })
        .collect();
    let link = Link::default();
    let unbound = |_: Host| None::<InstanceId>;
    let listed = || Listing {
        volume,
        attachment: holder.instance,
    };
    let (mut listing, mut refusals) = (listed(), Refusals::default());
    let mut recovery = RecoveryStatus::NO_ATTEMPT;
    let mut boot = BootClock::default();
    let last = Cell::new(0_u64);
    let now_us = || {
        let read = boot.now_us().or_else(|| {
            boot.clear_suspend();
            boot.now_us()
        });
        let now = match read {
            Some(now) => now.max(last.get()),
            None => {
                control.stop.store(true, Ordering::Release);
                std::thread::sleep(Duration::from_millis(1));
                last.get().saturating_add(1_000)
            }
        };
        last.set(now);
        device.borrow_mut().turn(now.saturating_mul(1_000));
        now
    };
    let role = Cell::new(None::<Role>);
    let vet = |client: &mut Client<Behind, Marks>,
               named: Role,
               volume: &VolumeRecord,
               shard: &ShardRecord| {
        role.set(Some(named));
        crate::host::ranges::vet(product, client, named, volume, shard)
    };
    let admit: Admit<'a> = Box::new(move |reach| device.borrow_mut().admit(reach));
    let connect = Admitted(move |kept: Kept| device.borrow_mut().connect(kept, arena));
    let mut witness_us = || last.get();
    let mut persist = |_: AttachKey| Err::<LocalRecord, AdmissionError>(AdmissionError::Record);
    let mut attached = || false;
    let (mut opens, mut record, mut sink) = (Lines::default(), Lines::default(), Lines::default());
    let time = Source::host();
    let hosted = Hosted::read_at_once(clocks()?, platform, Box::new(BootClock::default()), *budget);
    let planned = counts(
        &caps,
        product.body_check_cpus().len(),
        product.spdk().queue_pairs,
    );
    let composition = Composition {
        announce: Announce {
            link: &link,
            run: (
                std::process::id(),
                Incarnation::new(incarnation).ok_or("the incarnation")?,
            ),
            ended: None,
            unsettled: false,
            tries: TRIES,
            taken_us: 0,
        },
        inputs: &inputs,
        instance: &unbound,
        execution: Execution::new([0; EXECUTION]),
        client,
        local: &mut local,
        plane: &mut listing,
        refusals: &mut refusals,
        device: Fenced {
            connect,
            arena,
            clock: fencing,
            single: Some(Single {
                mapped: mapped.clone(),
                admit,
            }),
        },
        clock: Box::new(BootClock::default()),
        recovery: &mut recovery,
        attachment: Attachment {
            storage,
            clock: clocks()?,
            depth: product.depth(),
            grant: product.grant(),
            tick: product.tick(),
        },
        endpoint: Endpoint {
            config: caps,
            keys: Keys {
                principals: &PRINCIPALS,
                entries: &entries,
                epoch: 1,
                put: &PRINCIPALS,
            },
            transport,
            receive: view,
            body_check_cpus: product.body_check_cpus().to_vec(),
        },
        budget,
        serving: product.serving(Plane(Box::new(listed())), plan.config.periods, hosted),
        stop: &control.stop,
        witness_us: &mut witness_us,
        window_us: 0,
        persist: &mut persist,
        attached: &mut attached,
        record: &mut record,
        sink: &mut sink,
        opens: &mut opens,
        patience_us: PATIENCE_US,
        time: &time,
    };
    let began = monotonic_ns();
    let work = Cell::new(Work::default());
    let live_us = Cell::new(None::<u64>);
    let opening = Cell::new("refused");
    let ran = RefCell::new(serde_json::Value::Null);
    let totals = RefCell::new(serde_json::Value::Null);
    let dutied = RefCell::new(String::new());
    let (mut mark, mut seen, mut told) = (began, moved(), 0_u64);
    let stopped = Cell::new(None::<Result<(), String>>);
    let returned = RefCell::new(None::<T>);
    let ending = std::thread::scope(|threads| {
        let lane = |client: &mut Option<Client<Behind, Marks>>| {
            Lane::start(&gate, threads, client, storage, plan.seats.recovery)
        };
        let opened = |open: &Opening| {
            opening.set(match open {
                Opening::Warm(..) => "warm",
                Opening::Cold(..) => "cold",
                Opening::Fresh(..) => "fresh",
                Opening::Refused(_) => "refused",
            });
        };
        incarnate(
            (&gate, standby),
            composition,
            now_us,
            (vet, lane, opened),
            |owner: &mut Owner<'_, '_, '_, P, V::Disk, T>,
             duties: &Duties<'_, Behind, Marks, P>,
             now: u64| {
                let done = monotonic_ns();
                let mut counted = work.get();
                if counted.turns == 0 {
                    live_us.set(Some(done.saturating_sub(began) / 1_000));
                    control.live.store(true, Ordering::Release);
                    *ran.borrow_mut() = serde_json::json!({
                        "body_check_threads": owner.body_check_threads(),
                    });
                }
                let (at, census) = (moved(), owner.census());
                let works = at != seen || census.active + census.draining > 0;
                seen = at;
                counted.turns += 1;
                if works {
                    counted.worked += 1;
                    counted.busy_ns += done.saturating_sub(mark);
                }
                if now.saturating_sub(told) >= 1_000_000 {
                    told = now;
                    let (base, serve) = (owner.report(), owner.serve_report());
                    let (volume, put) = (owner.volume_report(), owner.put_report());
                    *totals.borrow_mut() = serde_json::json!({
                        "received": base.received, "sent": base.sent, "dropped": base.dropped,
                        "requests": serve.requests, "completed": serve.completed,
                        "errors": serve.errors, "published": put.published,
                        "reads_submitted": volume.reads_submitted,
                        "writes_submitted": volume.writes_submitted,
                        "writes_done": volume.writes_done,
                    });
                    *dutied.borrow_mut() = format!("open {:?}", duties.open());
                }
                let exit = control
                    .kill
                    .load(Ordering::Acquire)
                    .then(|| Exit::Fault("the cell ends this life with no clean stop".to_owned()));
                let end = monotonic_ns();
                if works {
                    counted.own_ns += end.saturating_sub(done);
                }
                counted.wall_ns = end.saturating_sub(began);
                work.set(counted);
                mark = end;
                exit
            },
            |held: Held<'_, '_, '_, P, V::Disk, T>| {
                control.stop.store(true, Ordering::Release);
                let mut device = device.borrow_mut();
                let (ended, transport) = match held {
                    Held::Driver { disk, transport } => (device.stop(disk), Some(transport)),
                    Held::Table { table, transport } => {
                        device.contain(table);
                        (Err(Cut::unproven("the fencer's table")), Some(transport))
                    }
                    Held::Volume { kept, transport } => {
                        device.contain(kept);
                        (Err(Cut::unproven("the volume")), Some(transport))
                    }
                    Held::Owner(owner) => {
                        device.contain(owner);
                        (Err(Cut::unproven("the owner")), None)
                    }
                    Held::Transport(transport) => (Ok(()), Some(transport)),
                    Held::Unwound(transport) => {
                        (Err(Cut::unproven("a release that unwound")), transport)
                    }
                };
                *returned.borrow_mut() = transport;
                let ended = ended.map_err(|cut| cut.what);
                stopped.set(Some(ended.clone()));
                ended
            },
            |_: u64| {
                control.stop.store(true, Ordering::Release);
                true
            },
        )
    });
    let Ending {
        exit,
        stopped: custody,
        ..
    } = ending;
    let transport = match custody {
        Stopped::Nothing(transport) => Some(transport),
        Stopped::Custody(_) => returned.borrow_mut().take(),
    };
    let stopped = stopped.take().unwrap_or(Ok(()));
    let work = work.get();
    let mut lines = opens.0;
    lines.extend(record.0);
    lines.extend(sink.0);
    let report = Report {
        owner_code: OWNER_CODE,
        card: LEFT_OUT,
        network: LEFT_OUT,
        store_ms: plan.store_ms,
        start: opening.get(),
        live_us: live_us.get(),
        closed_cleanly: matches!(exit, Exit::Stopped) && stopped.is_ok(),
        ended_by: format!("{exit:?}"),
        stopped,
        plan: planned,
        ran: ran.take(),
        selected: true,
        work,
        generator_ppm: work.generator_ppm(),
        totals: totals.take(),
        duties: dutied.take(),
        lines,
    };
    Ok(Life { report, transport })
}
