//! One life of the product's owner in the cell, from the plan of its configuration to the driver's detach.
//!
//! - CELL-ORDER: the cell itself orders the claim, the withheld attach, the check, the install, the stop and the
//!   detach of a volume that several hosts reach, each by the library's function. The order it follows is the owner
//!   program's: `run/stage.rs` lines 106 to 174 and `run/tenure.rs` lines 427 to 464 under
//!   `crates/kestrike-aws/src/bin/kestrike-owner/`. A change there reaches the cell by hand alone, so each record
//!   states [`START_ORDER`].

super::binding::head_form! {
use std::cell::{Cell, RefCell};
use std::num::{NonZeroU16, NonZeroU32, NonZeroU64};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::super::super::disk::SpdkDisk;
use super::super::super::native::{Native, Spdk};
use super::super::super::statistics::{EbsStatistics, StatisticsHandle};
#[cfg(any(test, kestrike_lab))]
use super::super::super::{BoundClaim, withheld};
use super::super::{PATIENCE, Unreachable};
use super::cap::{Capped, commands};
use super::clocked::Provider;
use super::device::{no_iommu_allowed, noted};
use super::loads::Flags;
use super::memory::{Far, Memory, Rings, TX_RING};
use super::owner::Cut;
use super::peer::{Prepares, Form, LaidLines, Watch, Wire};
use super::seconds::SECOND_US;
use crate::bind::{DeviceKind, FreshRecords, Mappings, Metadata, NvmeBinding, identity_reach};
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
use crate::failover::restart::LocalSource;
pub(super) use crate::host::config::ENGINE_BYTES;
use crate::host::config::{Client as Peer, ClockSource, Config};
use crate::host::duties::{
    LISTING_DEADLINE_US, LISTING_US, Open, PassAt, Passes, Periods, STATUS_US,
};
use crate::host::fencer::{Admit, Admitted, Connect, Connected, Kept};
use crate::host::incarnation::{
    Announce, Composition, Device as Fenced, Ending, Held, Opening, Serving, Single, Stopped,
};
use crate::host::lane::Plane;
use crate::host::link::{Incarnation, Link};
use crate::host::plan::{Hosted, INTERVALS, Plan as Product};
use crate::host::recover::Role;
use crate::host::serve::{Attachment, Endpoint};
use crate::host::time_namespace::Source;
use crate::host::{Duties, Exit, HostGate, Lane, incarnate};
use crate::native::{
    ArenaRegistration, DeviceStopped, DmaPolicy, DmaReport, Environment, Unregistered, Watchdog,
};
use crate::net::ownership::{Shard, ShardGeneration};
use crate::net::{Datagrams, DropReason, KeyEntry, Keys, Owner, PacketPool};
use crate::storage::device::connect::{
    ConnectError, FreshAdmission, SingleConnected, admit_fresh, connect_single_fresh,
    connect_single_restart,
};
use crate::storage::page_coverage::page_len;
use crate::storage::recovery::suffix::SuffixLog;
use crate::storage::store::sim::SimStore;
use crate::storage::store::{
    Client, FileLog, Item, Key, Outcome, Store, Unavailable, Watermark, WatermarkLog, Write,
};
use crate::storage::{
    AttachShape, AuthorityRefusal, Basis, BootClock, BufferArena, CaptureError, CpuSet, Disk, EngineBudget,
    FormatId, HeadSlots, LinuxPlatform, PhysicalClock, Platform, PoolKind, QuiesceStatus,
    ReportCounts, ReservationLimits, ServingClock, Shaped, SpdkAttachError, SpdkConfig, Storage,
};

pub(super) use super::loads::OWNER_CODE;
pub(super) const LEFT_OUT: &str = "left out";
const START_ORDER: &str = "the cell's, not the owner program's";
pub(super) const STORE_MS: u64 = 20;
const WORK_SIGN: &str = "a turn is work where a datagram was taken or sent, a drive command was given or ended, a verdict of a check was taken, an upkeep call ran, a Report was given or ended, a statistics page was taken, or the journal's pass or its store step moved on";
/// The `retry_max` and the `report_period_us` that `docs/sizing.md` states for an owner of a shared volume.
const REPORTED: (u32, u64) = (2, 1_000_000);
const SHARD: u32 = 1;
const HOST: u64 = 1;
const PATIENCE_US: u64 = 30_000_000;
const TRIES: NonZeroU32 = NonZeroU32::new(3).unwrap();
const PORTS: (u16, u16) = (4000, 4100);
const LINES: usize = 64;
const TIMES: usize = 1 << 16;
const TAKEN: Duration = Duration::from_secs(1);
const LOOK_US: u64 = 1_000;
const VIEW_US: u64 = 150_000;
const LISTED_US: u64 = 1_000_000;
pub(super) const KILLED: &str = "the cell ends this life with a fault";

#[derive(Clone)]
pub(super) struct Behind {
    store: Arc<Mutex<SimStore>>,
    times: Arc<Mutex<Vec<u32>>>,
    ms: u64,
}

impl Behind {
    pub(super) fn new(ms: u64) -> Self {
        Self {
            store: Arc::new(Mutex::new(SimStore::new())),
            times: Arc::default(),
            ms,
        }
    }

    fn answered<T>(&self, call: impl FnOnce(&mut SimStore) -> T) -> T {
        let began = std::time::Instant::now();
        std::thread::sleep(Duration::from_millis(self.ms));
        let answer = call(&mut self.store.lock().unwrap_or_else(PoisonError::into_inner));
        let us = u32::try_from(began.elapsed().as_micros()).unwrap_or(u32::MAX);
        let mut times = self.times.lock().unwrap_or_else(PoisonError::into_inner);
        if times.len() < TIMES {
            times.push(us);
        }
        answer
    }

    pub(super) fn timed(&self) -> Option<(usize, u32, u32)> {
        let mut times = (self.times.lock().unwrap_or_else(PoisonError::into_inner)).clone();
        times.sort_unstable();
        let least = *times.first()?;
        Some((times.len(), times[times.len() / 2], least))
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

    fn request_us(&self) -> Option<u64> {
        (self.store.lock().unwrap_or_else(PoisonError::into_inner)).request_us()
    }
}

#[derive(Clone)]
pub(super) struct Marks(std::path::PathBuf);

impl Marks {
    pub(super) const NAME: &'static str = "shipped-watermark";

    pub(super) fn laid(state: &std::path::Path) -> std::io::Result<Self> {
        let marks = Self(state.join(Self::NAME));
        marks.log()?.record(&Watermark::default())?;
        Ok(marks)
    }

    fn log(&self) -> std::io::Result<FileLog> {
        FileLog::new(self.0.clone())
    }
}

/// The calls of the lane's listing: their count, and the monotonic begin and end of each of the first [`LINES`].
type Calls = Arc<Mutex<(u64, Vec<[u64; 2]>)>>;

pub(super) struct Listing {
    volume: VolumeId,
    attachment: InstanceId,
    ms: u64,
    calls: Calls,
}

impl ControlPlane for Listing {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        if *volume != self.volume {
            return Err(Unlisted);
        }
        let began = monotonic_ns();
        std::thread::sleep(Duration::from_millis(self.ms));
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        calls.0 += 1;
        if calls.1.len() < LINES {
            calls.1.push([began, monotonic_ns()]);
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
    /// The operations and the bytes of a second that the owner's configuration states of the volume.
    pub rates: Option<(u64, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Seats {
    pub owner: Option<u32>,
    pub recovery: CpuSet,
    pub node: Option<u32>,
    pub peers: Vec<usize>,
    pub form: Form,
    pub watch: Watch,
    pub lines: LaidLines,
    pub changes: bool,
    pub prepares: Prepares,
    pub ttl_ms: u32,
}

impl Seats {
    #[cfg(test)]
    pub(super) fn unplaced() -> Self {
        Self {
            owner: None,
            recovery: CpuSet::empty(),
            node: None,
            peers: Vec::new(),
            form: Form::Laid,
            watch: Watch::None,
            lines: LaidLines::Cache,
            changes: false,
            prepares: Prepares::Authority,
            ttl_ms: super::peer::TTL_MS,
        }
    }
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
    /// What each listing waits, in milliseconds, and the listing period in microseconds.
    pub(super) listing: (u64, u64),
}

/// The processors of the checks: `picked`, the product's own choice, or, where the seat's set spans two memory nodes and
/// that choice lies on the other one, as many of the set's highest processors on the owner's `node`, or all it has there.
/// The checks read the owner's buffers, which lie on its node; the lane and its helpers may stand apart.
pub(super) fn near(
    picked: &[usize],
    recovery: CpuSet,
    node: Option<u32>,
    node_of: impl Fn(usize) -> Option<u32>,
) -> Vec<usize> {
    let on = |cpu: &usize| node_of(*cpu) == node;
    let own: Vec<usize> = recovery.cpus().filter(on).collect();
    if node.is_none() || own.is_empty() || picked.iter().all(on) {
        return picked.to_vec();
    }
    own[own.len().saturating_sub(picked.len())..].to_vec()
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

    /// [`Self::of_owner_on`] by the host's own reading of its processors' nodes.
    pub(super) fn of_owner(
        sizes: &Sizes,
        drive: &NvmeBinding,
        placed: (&std::path::Path, InstanceId),
        seats: Seats,
        store_ms: u64,
        of: (u8, u8),
    ) -> Result<Self, String> {
        let node_of = &super::binding::node_of;
        Self::of_owner_on(sizes, drive, placed, seats, store_ms, of, node_of)
    }

    /// The plan of the owner `of` of `drive`, whose seats `node_of` lays on the memory nodes of the processors.
    pub(super) fn of_owner_on(
        sizes: &Sizes,
        drive: &NvmeBinding,
        (state, instance): (&std::path::Path, InstanceId),
        seats: Seats,
        store_ms: u64,
        (owners, index): (u8, u8),
        node_of: &dyn Fn(u32) -> Option<u32>,
    ) -> Result<Self, String> {
        use crate::failover::bounds::Bounds;
        use crate::host::config::RESERVATION_COMMANDS;
        use crate::storage::ReservationLimits;
        let limits = ReservationLimits::new(8, RESERVATION_COMMANDS, 100_000, 200_000)
            .map_err(|refusal| format!("reservation limits: {refusal:?}"))?;
        let (retries, report_period_us) = match identity_reach(drive.kind, drive.pci) {
            Reach::Shared => REPORTED,
            Reach::Instance | Reach::Attached => (3, 90_000),
        };
        let bounds = Bounds::new(8, retries, 10_000_000, 100_000, report_period_us, 1_000)
            .map_err(|refusal| format!("bounds: {refusal:?}"))?;
        let call = store_ms.saturating_mul(1_000).saturating_add(5_000);
        let periods = Periods::new(&bounds, VIEW_US, LISTED_US, (call, call))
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
            engine_absent: false,
            volume_iops: sizes.rates.map(|(operations, _)| operations),
            volume_bytes_per_sec: sizes.rates.map(|(_, bytes)| bytes),
            owners,
            clock: ClockSource::Fixture,
            store_call_us: 0,
            attachment: instance,
        };
        let facts = AttachShape::facts(drive.kind);
        let refused = match seats.prepares {
            Prepares::Authority => None,
            Prepares::Begin => (facts.put_ahead == 0).then_some("PREPARE"),
            Prepares::Window | Prepares::Whole => {
                (facts.put_ahead_large < 2).then_some("PREPARE and first fragments")
            }
        };
        if let Some(sent) = refused {
            return Err(format!(
                "the peers send a larger fill's {sent} with its BEGIN, and the plan of {} takes no {} ahead of its READY",
                drive.kind.name(),
                if sent == "PREPARE" { "fragment" } else { "window" }
            ));
        }
        let product = Product::of_owner(&config, seats.recovery, Some(drive), index)
            .map_err(|refused| format!("the product's plan: {refused}"))?;
        let product = match seats.owner {
            Some(_) => {
                let node_of = |cpu: usize| {
                    let cpu = u32::try_from(cpu).ok();
                    cpu.and_then(node_of)
                };
                let picked = product.body_check_cpus();
                let checks = near(picked, seats.recovery, seats.node, node_of);
                product.seated(seats.recovery, (&checks, None), seats.node)?
            }
            None => product,
        };
        let mut seats = seats;
        if seats.owner.is_some() {
            for &cpu in product.body_check_cpus() {
                seats.recovery.remove(cpu);
            }
        }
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
            listing: (0, LISTED_US),
        })
    }

    /// The plan of an owner whose lane waits `ms` for each listing of the volume's attachments and lists at the
    /// product's period. With 0 the listing answers at once, and the plan keeps its shorter period.
    ///
    /// The view period grows where the listing's deadline asks it, and the suffix steps keep theirs.
    pub(super) fn listing(mut self, ms: u64) -> Result<Self, String> {
        let Some(step) = NonZeroU64::new(VIEW_US).filter(|_| ms > 0) else {
            return Ok(self);
        };
        let store = self.config.periods.store_deadline_us();
        let deadline = ms.saturating_mul(1_000).saturating_add(5_000);
        let deadline = deadline.min(LISTING_DEADLINE_US);
        let least = store.saturating_mul(2).saturating_add(deadline.max(store));
        let view = VIEW_US.max(least.saturating_add(1));
        let periods = Periods::new(&self.config.bounds, view, LISTING_US, (store, deadline));
        let periods = periods.map_err(|refusal| format!("the listing's periods: {refusal:?}"))?;
        self.config.periods = periods.with_step(step);
        self.listing = (ms, LISTING_US);
        Ok(self)
    }

    pub(super) fn product(&self) -> &Product {
        &self.product
    }

    pub(super) fn mapped(&self) -> &NvmeBinding {
        &self.mapped
    }

    #[cfg(any(test, kestrike_lab))]
    pub(super) fn state(&self) -> &std::path::Path {
        &self.config.state
    }

    pub(super) fn seats(&self) -> &Seats {
        &self.seats
    }

    pub(super) fn limits(&self) -> crate::storage::ReservationLimits {
        self.config.limits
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
            config: self.owner(storage)?,
        })
    }

    /// The owner's configuration by the product's plan. Under `Prepares::Begin` it states the word for larger bodies beside the plan's word for a single fragment.
    pub(super) fn owner<P: Platform>(
        &self,
        storage: &Storage<P>,
    ) -> Result<crate::net::OwnerConfig, String> {
        let mut caps = self.product.owner(storage)?;
        caps.put.ahead_large = match self.seats.prepares {
            Prepares::Authority | Prepares::Window => caps.put.ahead_large,
            Prepares::Begin => caps.put.ahead.min(1),
            Prepares::Whole => caps.put.window,
        };
        Ok(caps)
    }
}

#[derive(Debug, Default)]
pub(super) struct Control {
    pub live: AtomicBool,
    pub stop: AtomicBool,
    /// While set, [`Flags::stop`] sets `fault` in place of `stop`. The owner's turn reads `stop` behind the hook, and would end the life clean ahead of the hook's fault.
    pub kill: AtomicBool,
    pub fault: AtomicBool,
    pub phase: AtomicU32,
    pub taken: AtomicU32,
    pub journal: AtomicBool,
    pub looks: AtomicBool,
    pub evicts: AtomicBool,
    pub written: std::sync::atomic::AtomicU64,
    pub command: std::sync::atomic::AtomicU64,
    pub unjournaled: AtomicBool,
    /// While set, [`Flags::stop`] asks the owner's hook for the stop, in a test build. The hook gives it in a turn that owes nothing, so no poll of the owner stands between that turn and the release of its volume.
    pub settles: AtomicBool,
    pub asked: AtomicBool,
    /// What the owner owed in its last turn behind that ask.
    pub owed: Mutex<Vec<&'static str>>,
}

impl Control {
    pub(super) fn commanded(&self) {
        let (set, kept) = (Ordering::AcqRel, Ordering::Acquire);
        let now = super::loads::clock().unwrap_or(0);
        let _ = (self.command).compare_exchange(0, now, set, kept);
    }
}

impl Flags for Control {
    fn command(&self) -> Option<u64> {
        Some(self.command.load(Ordering::Acquire)).filter(|&at| at != 0)
    }

    fn live(&self) -> bool {
        self.live.load(Ordering::Acquire)
    }

    /// Returns once the owner's hook has closed the phase before `index` and opened `index`.
    fn phase(&self, index: u32) {
        self.phase.store(index, Ordering::Release);
        let asked = std::time::Instant::now();
        while self.taken.load(Ordering::Acquire) != index && asked.elapsed() < TAKEN {
            std::thread::yield_now();
        }
    }

    fn stop(&self) {
        let settles = cfg!(test) && self.settles.load(Ordering::Acquire);
        if settles {
            let asked = std::time::Instant::now();
            self.asked.store(true, Ordering::Release);
            while !self.stop.load(Ordering::Acquire) && asked.elapsed() < Duration::from_micros(PATIENCE_US) {
                std::thread::yield_now();
            }
        }
        let ends = match self.kill.load(Ordering::Acquire) {
            true => &self.fault,
            false => &self.stop,
        };
        ends.store(true, Ordering::Release);
        if settles {
            let owed = self.owed.lock().unwrap_or_else(PoisonError::into_inner);
            assert!(owed.is_empty(), "no turn settled ahead of the stop: the last one still owed {owed:?}");
        }
    }

    fn evicts(&self) -> bool {
        self.looks.store(true, Ordering::Release);
        let asked = std::time::Instant::now();
        while self.looks.load(Ordering::Acquire) && asked.elapsed() < TAKEN {
            std::thread::yield_now();
        }
        self.evicts.load(Ordering::Acquire)
    }
}

fn unauthorized<D>(refused: AdmissionError) -> ConnectError<D> {
    ConnectError::Attach(SpdkAttachError::Authority(refused))
}

pub(super) trait Device<'a, P: Platform> {
    type Disk: Disk;

    fn admit(&mut self, reach: Reach) -> Result<FreshAdmission, SpdkAttachError>;

    fn connect(&mut self, kept: Kept, arena: &'a BufferArena<P>) -> SingleConnected<Self::Disk>;

    fn head(&self) -> Option<HeadSlots> {
        None
    }

    /// Takes the format of the roots that the serving owner wrote or loaded on `disk`, once a life.
    fn rooted(&mut self, _format: FormatId, _disk: &Self::Disk) {}

    /// The driver of a volume that several hosts reach, with the authority of the owner's `role` installed on it.
    fn install(&mut self, _role: Option<Role>) -> Connected<Self::Disk> {
        Err(unauthorized(AdmissionError::Binding))
    }

    /// Stops a controller that was attached ahead of the records and that no connect took.
    fn untaken(&mut self) -> Result<(), Cut> {
        Ok(())
    }

    /// The handle that asks `disk` for its volume's statistics page.
    fn statistics(&self, _disk: &Self::Disk) -> Option<StatisticsHandle> {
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
    pub store: serde_json::Value,
    pub listing_ms: u64,
    pub listings: serde_json::Value,
    pub clock: &'static str,
    pub start_order: &'static str,
    pub start: &'static str,
    pub live_us: Option<u64>,
    pub loaded: Option<[u64; 2]>,
    pub closed_cleanly: bool,
    pub ended_by: String,
    pub stopped: Result<(), String>,
    pub plan: serde_json::Value,
    pub ran: serde_json::Value,
    pub selected: bool,
    pub sessions: serde_json::Value,
    pub seats: serde_json::Value,
    pub work: Work,
    pub work_sign: &'static str,
    pub generator_ppm: u64,
    pub totals: serde_json::Value,
    pub owner_refused: Vec<serde_json::Value>,
    pub phase_work: Vec<serde_json::Value>,
    pub hits_hashed: Vec<serde_json::Value>,
    pub evicted: Vec<serde_json::Value>,
    pub passes: Vec<serde_json::Value>,
    pub stood: Vec<serde_json::Value>,
    pub commands: Vec<serde_json::Value>,
    /// For each phase, the fills that began to wait for a fill record: the growth of the owner's `PutReport::record_waits`.
    pub record_waits: Vec<serde_json::Value>,
    /// For each phase, the growth of the owner's `PutReport::command_waits`.
    pub command_waits: Vec<serde_json::Value>,
    /// For each phase, the fewest free blocks of the owner's log, as [`Room`] read them.
    pub journal_least_room: Vec<serde_json::Value>,
    /// For each phase, the datagrams the owner dropped, by the name of each `DropReason` that grew.
    pub dropped_by: Vec<serde_json::Value>,
    pub arena_bytes: u64,
    pub hugepages: serde_json::Value,
    pub engine_bytes: u64,
    pub keys_max: u64,
    pub slots: u32,
    pub depth: u16,
    pub volume_rates: serde_json::Value,
    pub reservation_reports: serde_json::Value,
    pub held_back: serde_json::Value,
    pub drive_seconds: Vec<serde_json::Value>,
    pub journal_from: &'static str,
    pub journal: Vec<serde_json::Value>,
    pub duties: String,
    pub lines: Vec<String>,
}

impl Report {
    /// What the owner evicted from the begin of the phase named `name` to its last look, which the turn that sees the stop
    /// takes.
    pub(super) fn evicted_behind(&self, name: &str, phases: &[super::loads::Stated]) -> u64 {
        let at = phases.iter().position(|phase| phase.name == name);
        let ahead = self.evicted.iter().take(at.unwrap_or(phases.len()));
        let ahead = ahead.filter_map(serde_json::Value::as_u64).sum();
        let total = self.totals["evicted"].as_u64().unwrap_or(0);
        at.map_or(0, |_| total.saturating_sub(ahead))
    }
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
        let line = String::from_utf8_lossy(line);
        self.0.push(line.trim_end().to_owned());
        Ok(line.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The shape of the attach, with the bound of the blocks that a pass may leave to the one behind it.
fn stated(
    shaped: &Shaped,
    (queue_pairs, body_checkers): (u32, usize),
    defer_blocks: Option<u64>,
) -> serde_json::Value {
    let get_bytes = match shaped.get_bytes {
        Some(bytes) => serde_json::json!(bytes),
        None => serde_json::json!("unbounded"),
    };
    serde_json::json!({
        "gets": shaped.gets,
        "get_bytes": get_bytes,
        "puts": shaped.puts,
        "small_puts": shaped.small_puts,
        "open_writes": shaped.open_writes,
        "write_commands": shaped.write_commands,
        "read_buffers": shaped.read_buffers,
        "write_buffers": shaped.write_buffers,
        "maintain": shaped.maintain,
        "read_ops": shaped.shape.read_ops,
        "read_commands": shaped.shape.read_commands,
        "read_ahead": shaped.shape.read_ahead,
        "buffer_bytes": shaped.shape.buffer_bytes,
        "table_depth": shaped.shape.table_depth,
        "metadata_commands": shaped.shape.metadata_commands,
        "write_join": shaped.shape.write_join,
        "queue_pairs": queue_pairs,
        "body_checkers": body_checkers,
        "defer_blocks": defer_blocks,
    })
}

const REFUSALS: [&str; 33] = [
    "dropped",
    "maintenance_refused",
    "serve_refused_busy",
    "serve_refused_peer",
    "serve_refused_table",
    "serve_refused_reads",
    "serve_refused_draining",
    "serve_refused_deadline",
    "serve_errors",
    "serve_dropped_replies",
    "put_refused_live",
    "put_refused_global_cap",
    "put_refused_peer_share",
    "put_refused_get_backlog",
    "put_refused_lane_guard",
    "put_refused_namespace",
    "put_refused_fill_slots",
    "put_refused_class",
    "put_refused_journal",
    "put_run_wait_refused",
    "put_refused_in_progress",
    "put_refused_other",
    "put_reserve_refused",
    "put_failed_receive",
    "put_failed_publish",
    "put_record_refused",
    "put_failed_timed_out",
    "put_cancelled",
    "put_failed_other",
    "reads_refused",
    "writes_refused",
    "reads_failed",
    "writes_failed",
];

/// Each `DropReason`, at the index of its count in `OwnerReport::dropped_by`.
const DROPS: [DropReason; DropReason::COUNT] = [
    DropReason::NoPeer,
    DropReason::Vacant,
    DropReason::Truncated,
    DropReason::Version,
    DropReason::Malformed,
    DropReason::Unauthenticated,
    DropReason::Session,
    DropReason::Kind,
    DropReason::Body,
    DropReason::Declined,
];

fn refusals<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
) -> [u64; REFUSALS.len()] {
    let (base, serve) = (owner.report(), owner.serve_report());
    let (put, volume) = (owner.put_report(), owner.volume_report());
    [
        base.dropped,
        base.maintenance_refused,
        serve.refused_pressure.busy,
        serve.refused_pressure.peer,
        serve.refused_pressure.table,
        serve.refused_pressure.reads,
        serve.refused_draining,
        serve.refused_deadline,
        serve.errors,
        serve.dropped_replies,
        put.refused_live,
        put.refused_global_cap,
        put.refused_peer_share,
        put.refused_get_backlog,
        put.refused_lane_guard,
        put.refused_namespace,
        put.refused_fill_slots,
        put.refused_class,
        put.refused_journal,
        put.run_wait_refused,
        put.refused_in_progress,
        put.refused_other,
        put.reserve_refused,
        put.failed_receive,
        put.failed_publish,
        put.record_refused,
        put.failed_timed_out,
        put.cancelled,
        put.failed_other,
        volume.reads_refused,
        volume.writes_refused,
        volume.reads_failed,
        volume.writes_failed,
    ]
}

fn since(before: &[u64; REFUSALS.len()], after: &[u64; REFUSALS.len()]) -> serde_json::Value {
    let named = REFUSALS.iter().zip(before.iter().zip(after));
    named
        .map(|(name, (before, after))| ((*name).to_owned(), after.saturating_sub(*before).into()))
        .collect::<serde_json::Map<String, serde_json::Value>>()
        .into()
}

/// [`journal`] states `BUSY` as `unread` while another thread holds the capture mutex.
const BUSY: &str = "Unavailable";

fn journal<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
    duties: Open,
) -> (bool, Option<(u64, u64)>, serde_json::Value) {
    let read = (owner.storage()).with_suffix(|log| {
        let floor = log.turning().unwrap_or(log.recorded().start);
        let used = log.head().saturating_sub(floor);
        (log.is_open(), log.durable(), used, free(log), log.head())
    });
    match read {
        Ok((open, durable, used, free, head)) => {
            let stated = serde_json::json!({
                "open": open,
                "blocks_in_use": used,
                "blocks_free": free.map(|(_, free)| free),
                "blocks_sealed": head,
                "blocks_durable": durable,
                "duties": format!("{duties:?}"),
            });
            (open && duties == Open::Opened, free, stated)
        }
        Err(CaptureError::Unavailable) => (false, None, serde_json::json!({"unread": BUSY})),
        Err(error) => {
            let unread = serde_json::json!({"unread": format!("{error:?}")});
            (false, None, unread)
        }
    }
}

/// What `owner` owes that a teardown would poll it for, or that could hold the log at the teardown's look. `idle` says
/// that its store's lane has no job.
#[cfg(test)]
fn owed<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
    idle: bool,
) -> Vec<&'static str> {
    let blocks = (owner.storage()).with_suffix(|log| log.backlog(|| None).map(|log| log.blocks));
    let owes = [
        (!matches!(blocks, Ok(Some(0))), "a journal read with no block to write"),
        (owner.fills_unrecorded(), "the record of a fill"),
        (!idle, "the end of a job on its store's lane"),
    ];
    (owes.into_iter().filter(|(owes, _)| *owes)).map(|(_, what)| what).collect()
}

/// The head of an open log and the free blocks between it and the log's capacity.
fn free(log: &SuffixLog) -> Option<(u64, u64)> {
    log.headroom().map(|(free, _)| (log.head(), free))
}

/// The fewest free blocks of the owner's log in a phase.
///
/// The log's head and its capacity only rise while it is open, and a checkpoint's settled floor raises the capacity.
/// The room is therefore least right ahead of such a rise, where neither end of a phase shows it. Each look holds the
/// head it reads against the capacity of the look before: a block sealed behind the rise counts as one ahead of it, so
/// the stated room is never above the true one, and below it by what the owner seals between two looks at the most.
#[derive(Default)]
pub(super) struct Room {
    capacity: Option<u64>,
    least: Option<u64>,
}

impl Room {
    /// Takes one reading of [`free`]. A log that is not open has no capacity to hold the next head against.
    pub(super) fn looked(&mut self, read: Option<(u64, u64)>) {
        self.capacity = read.map(|(head, free)| {
            let capacity = head.saturating_add(free);
            let before = self.capacity.unwrap_or(capacity).min(capacity);
            let free = before.saturating_sub(head);
            self.least = Some(self.least.map_or(free, |least| least.min(free)));
            capacity
        });
    }

    /// Takes the reading at a phase's end and states the phase's least. The next phase begins with that reading.
    pub(super) fn closed(&mut self, read: Option<(u64, u64)>) -> serde_json::Value {
        self.looked(read);
        std::mem::replace(&mut self.least, read.map(|(_, free)| free)).into()
    }
}

/// A phase's passes by the owner's counts at its begin and its end, the longest that ended inside it, and the begin and
/// the end of each that touched it, in microseconds on the clock of the phase's `begin_ns`.
///
/// An instant is that of the turn behind which the owner's counts told of it.
#[derive(Default)]
pub(super) struct Passed {
    began: Passes,
    last: Passes,
    longest_us: u64,
    open: Option<u64>,
    each: Vec<(u64, Option<u64>)>,
}

impl Passed {
    /// Takes the owner's counts behind the turn that ended at `at_us`. A turn ends one pass at the most and begins one
    /// at the most.
    pub(super) fn turned(&mut self, now: Passes, at_us: u64) {
        if now.ended != self.last.ended {
            self.longest_us = self.longest_us.max(now.last_us);
            let begun = self
                .open
                .take()
                .unwrap_or(at_us.saturating_sub(now.last_us));
            self.each.push((begun, Some(at_us)));
        }
        if now.begun != self.last.begun && now.begun > now.ended {
            self.open = Some(at_us);
        }
        self.last = now;
    }

    pub(super) fn closed(&mut self) -> serde_json::Value {
        let (began, last, longest_us) = (self.began, self.last, self.longest_us);
        (self.began, self.longest_us) = (last, 0);
        let mut each = std::mem::take(&mut self.each);
        each.extend(self.open.map(|begun| (begun, None)));
        serde_json::json!({
            "begun": last.begun - began.begun,
            "ended": last.ended - began.ended,
            "longest_ms": longest_us / 1_000,
            "at_the_end": match last.begun > last.ended {
                true => "a pass at work",
                false => "no pass",
            },
            "each": each,
        })
    }
}

fn commands_stated() -> serde_json::Value {
    let [reads, writes] = super::seconds::commands().map(|kind| kind.stated());
    serde_json::json!({"reads": reads, "writes": writes})
}

/// The commands that the owner had given the device and not seen end.
fn standing<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
) -> serde_json::Value {
    let volume = owner.volume_report();
    let left = |given: u64, ended: [u64; 2]| given.saturating_sub(ended[0] + ended[1]);
    serde_json::json!({
        "reads": left(volume.reads_submitted, [volume.reads_done, volume.reads_failed]),
        "writes": left(volume.writes_submitted, [volume.writes_done, volume.writes_failed]),
        "metadata": left(volume.metadata_submitted, [volume.metadata_done, volume.metadata_failed]),
    })
}

fn placed(at: usize, entry: serde_json::Value, into: &mut Vec<serde_json::Value>) {
    if into.len() <= at {
        into.resize(at + 1, serde_json::Value::Array(Vec::new()));
    }
    into[at] = entry;
}

/// What the owner's hook saw of the Reports by which an owner of shared reach renews its serving window.
#[derive(Default)]
struct Reports {
    counts: ReportCounts,
    /// The submission of the last Report that renewed the window, on the owner's boot clock.
    renewed_at: Option<u64>,
    renewals: u64,
    longest_age_us: u64,
    failures: u64,
    failed: Vec<serde_json::Value>,
}

impl Reports {
    fn ended(&self) -> u64 {
        self.counts.ended.saturating_add(self.counts.given_up)
    }

    /// Judges one turn's reading. A Report failed where it passed its deadline, and where it ended and the window
    /// kept its start. The first reading takes the bring-up's Reports, whose ends it did not see: of those it counts
    /// the late ones alone.
    fn seen(
        &mut self,
        (counts, start): (ReportCounts, Option<u64>),
        now: u64,
        refusal: impl FnOnce() -> Option<AuthorityRefusal>,
    ) {
        let first = self.renewed_at.is_none() && self.counts == ReportCounts::default();
        let age = self.renewed_at.map_or(0, |at| now.saturating_sub(at));
        self.longest_age_us = self.longest_age_us.max(age);
        let late = counts.given_up.saturating_sub(self.counts.given_up);
        let ended = counts.ended > self.counts.ended && !first;
        let renewed = start.is_some() && start != self.renewed_at;
        if renewed {
            self.renewed_at = start;
            self.renewals += 1;
        }
        self.counts = counts;
        let unrenewed = ended && !renewed;
        if late > 0 || unrenewed {
            self.failures += late + u64::from(unrenewed);
            if self.failed.len() < LINES {
                let why = match late {
                    0 => "it renewed nothing",
                    _ => "it passed its deadline",
                };
                let refusal = refusal().map(|refusal| format!("{refusal:?}"));
                let failed = serde_json::json!({"at_us": now, "why": why, "refusal": refusal});
                self.failed.push(failed);
            }
        }
    }

    fn stated(self, bounds: &crate::failover::bounds::Bounds) -> serde_json::Value {
        serde_json::json!({
            "period_us": bounds.report_period(),
            "deadline_us": bounds.report_deadline(),
            "window_us": bounds.window(),
            "sent": self.counts.submitted,
            "ended": self.counts.ended,
            "past_deadline": self.counts.given_up,
            "renewals": self.renewals,
            "longest_age_us": self.longest_age_us,
            "failures": self.failures,
            "failed": self.failed,
        })
    }
}

/// The four counters of a statistics page that say for how many microseconds a limit held commands back: the volume's
/// operations and bytes, then the instance's. Behind them the commands that the volume ended.
type Limited = [u64; 5];

/// Whether a device of `kind` has a statistics page of its own: each EBS volume has one.
pub(super) fn states_seconds(kind: DeviceKind) -> bool {
    kind != DeviceKind::Nvme
}

fn limited(page: &EbsStatistics) -> Limited {
    [
        page.volume_exceeded_iops_us,
        page.volume_exceeded_throughput_us,
        page.instance_exceeded_iops_us,
        page.instance_exceeded_throughput_us,
        page.read_ops.wrapping_add(page.write_ops),
    ]
}

/// The time between two looks at the driver's latest page. Each look takes the lock that the driver publishes under.
const PAGE_LOOK_US: u64 = 1_000;

/// The time for which its limits held a volume's commands back and the commands that it ended, second by second of each
/// phase. A second with no command is one in which the volume stood idle or held every command back.
///
/// The pages are those of the owner's own asks, one 1.005 s behind the end of the last. An `io2` volume ends one page in
/// 990 ms and an `st1` volume one in 1,000 ms, each read on one volume, so a second asker would take every second page.
///
/// Two readings of one phase that stand next to each other bound a second. A reading that failed bounds none, and two
/// readings that stand two seconds apart or more bound none. The rest of a phase ahead of its first reading and behind
/// its last one is not stated.
pub(super) struct HeldBack {
    page: StatisticsHandle,
    phase: u32,
    look_us: u64,
    /// The number of the last page seen.
    seen: u64,
    last: Option<(u64, Limited)>,
    asked: u64,
    failed: u64,
    turns: u64,
    seconds: Vec<(u32, u64, u64, Limited)>,
}

impl HeldBack {
    pub(super) fn over(page: StatisticsHandle) -> Self {
        Self {
            page,
            phase: 0,
            look_us: 0,
            seen: 0,
            last: None,
            asked: 0,
            failed: 0,
            turns: 0,
            seconds: Vec::new(),
        }
    }

    /// Begins `phase`. The first page that ends in it is its first reading. Phase 0 keeps none.
    pub(super) fn begins(&mut self, phase: u32) {
        (self.phase, self.last) = (phase, None);
    }

    /// Takes the driver's latest page if it ended behind the last look. True for a turn that took a page of a phase.
    pub(super) fn look(&mut self, now: u64) -> bool {
        if now < self.look_us {
            return false;
        }
        self.look_us = now + PAGE_LOOK_US;
        let seen = self.seen;
        let Some(read) = self.page.latest().filter(|read| read.sequence != seen) else {
            return false;
        };
        self.seen = read.sequence;
        if self.phase == 0 {
            return false;
        }
        self.asked += 1;
        self.turns += 1;
        let read = read.outcome.ok().map(|page| (now, limited(&page)));
        self.failed += u64::from(read.is_none());
        if let Some(((from, before), (at, counts))) = self.last.zip(read) {
            if at - from < 2 * SECOND_US {
                let held = std::array::from_fn(|of| counts[of].saturating_sub(before[of]));
                self.seconds.push((self.phase, at, at - from, held));
            } else {
                self.failed += 1;
            }
        }
        self.last = read;
        true
    }

    /// Each second names its phase by the index alone.
    pub(super) fn stated(self) -> serde_json::Value {
        let second = |(phase, at_us, span_us, held): (u32, u64, u64, Limited)| {
            serde_json::json!({
                "index": phase,
                "at_us": at_us,
                "span_us": span_us,
                "volume_iops_us": held[0],
                "volume_bytes_us": held[1],
                "instance_iops_us": held[2],
                "instance_bytes_us": held[3],
                "commands": held[4],
            })
        };
        serde_json::json!({
            "every_ms": SECOND_US / 1_000,
            "asked": self.asked,
            "failed": self.failed,
            "turns": self.turns,
            "seconds": self.seconds.into_iter().map(second).collect::<Vec<_>>(),
        })
    }
}

/// What the vetting step leaves for the connect, and the connect for the turns and the report.
#[derive(Default)]
struct Joined {
    role: Cell<Option<Role>>,
    ran: Cell<Option<(Shaped, u32)>>,
    page: Cell<Option<StatisticsHandle>>,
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

/// The owner's counts of what a turn moves: datagrams, drive commands, verdicts taken and upkeep calls.
type Counts = [u64; 4];

/// A turn that takes a verdict settles a fragment or a hit, and one whose upkeep call ran evicts or certifies. Either
/// can pass with no datagram and no drive command.
pub(super) fn counts<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
    datagrams: u64,
) -> Counts {
    [
        datagrams,
        commands(),
        owner.verdicts_taken(),
        owner.maintenance_calls(),
    ]
}

#[derive(Default)]
pub(super) struct Sign {
    counts: Counts,
    pass: PassAt,
}

impl Sign {
    pub(super) fn works<S: Store, L: WatermarkLog, P: Platform>(
        &mut self,
        duties: &Duties<'_, S, L, P>,
        counts: Counts,
    ) -> bool {
        let stepped = duties.pass_stepped(&mut self.pass);
        self.moved(counts) || stepped
    }

    pub(super) fn moved(&mut self, counts: Counts) -> bool {
        std::mem::replace(&mut self.counts, counts) != counts
    }
}

/// The turns of one phase that the thread's busy time leaves out. A turn that did nothing costs about the shortest of
/// them, so `over_shortest_ns` bounds the work that the others may hold.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct LeftOut {
    turns: u64,
    ns: u64,
    longest: u64,
    shortest: u64,
}

impl LeftOut {
    pub(super) fn take(&mut self, ns: u64) {
        self.shortest = match self.turns {
            0 => ns,
            _ => self.shortest.min(ns),
        };
        self.turns += 1;
        self.ns += ns;
        self.longest = self.longest.max(ns);
    }

    pub(super) fn stated(&self) -> serde_json::Value {
        serde_json::json!({
            "turns": self.turns,
            "ns": self.ns,
            "longest_ns": self.longest,
            "shortest_ns": self.shortest,
            "over_shortest_ns": self.ns - self.shortest * self.turns,
        })
    }
}

fn monotonic_ns() -> u64 {
    crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC).unwrap_or(0)
}

fn reading_ns() -> u64 {
    let from = monotonic_ns();
    let last = (0..1_024).fold(from, |_, _| monotonic_ns());
    last.saturating_sub(from) / 1_024
}

#[cfg(test)]
struct Polled(bool);

#[cfg(test)]
impl Polled {
    fn set() -> Self {
        Self(crate::storage::volume::WAIT_RECOVERY.replace(false))
    }
}

#[cfg(test)]
impl Drop for Polled {
    fn drop(&mut self) {
        crate::storage::volume::WAIT_RECOVERY.set(self.0);
    }
}

/// The build that made a record: its executable, that file's digest, the commit its operator states and its two
/// switches. A digest that does not read is null.
pub(super) fn build(commit: Option<&str>) -> serde_json::Value {
    let executable = match (cfg!(test), cfg!(debug_assertions)) {
        (true, _) => "test",
        (false, true) => "debug",
        (false, false) => "release",
    };
    serde_json::json!({
        "executable": executable,
        "program_sha256": super::tools::built().ok(),
        "commit": commit,
        "measure": cfg!(feature = "measure"),
        "kestrike_lab": cfg!(kestrike_lab),
    })
}

pub(super) const STARTS: bool = cfg!(any(test, kestrike_lab));

#[cfg(test)]
fn gates(_: &FreshRecords<'_>) -> Result<(HostGate, StandbyGate), String> {
    Ok((HostGate::serving(), StandbyGate::qualified()))
}

/// The host's answer to whether this lab build was built on it, ahead of the run's first device.
#[cfg(all(kestrike_lab, not(test)))]
pub(super) fn built_here() -> Result<(), String> {
    let asked = crate::host::BuiltHere::ask(&crate::bind::Host::system());
    asked.map(drop).map_err(|refused| refused.to_string())
}

#[cfg(not(all(kestrike_lab, not(test))))]
pub(super) fn built_here() -> Result<(), String> {
    Ok(())
}

#[cfg(all(kestrike_lab, not(test)))]
fn gates(local: &FreshRecords<'_>) -> Result<(HostGate, StandbyGate), String> {
    let admitted = local.lock.admitted_binding(local.host, local.metadata);
    let (assignment, _) = admitted.map_err(|error| format!("the assignment: {error:?}"))?;
    if assignment.fields().content != crate::failover::assignment::Content::Format {
        return Err("the assignment gives no permission to format".to_owned());
    }
    let here = crate::host::BuiltHere::ask(local.host).map_err(|refused| refused.to_string())?;
    let qualification = crate::host::LabQualification::new(&assignment, here);
    Ok((
        HostGate::lab(&qualification),
        StandbyGate::lab(&qualification),
    ))
}

#[cfg(not(any(test, kestrike_lab)))]
fn gates(_: &FreshRecords<'_>) -> Result<(HostGate, StandbyGate), String> {
    Err(UNSTARTED.to_owned())
}

#[cfg(not(any(test, kestrike_lab)))]
const UNSTARTED: &str = "the product's owner starts in a lab build of this program alone";

fn seeded(plan: &Plan, (store, marks): (&Behind, &Marks), holder: &Holder) -> Result<(), String> {
    let shard = Shard::new(plan.shard).ok_or("the shard")?;
    let unopened = |error: std::io::Error| format!("the store's client: {error}");
    let log = marks.log().map_err(unopened)?;
    let mut client = Client::open(store.clone(), log).map_err(unopened)?;
    match client.read::<ShardRecord>(Key::Shard(shard)) {
        Ok(_) => return Ok(()),
        Err(crate::storage::store::StoreError::Absent) => {}
        Err(error) => return Err(format!("the shard record: {error:?}")),
    }
    let page_cap = u32::try_from(page_len(INTERVALS)).ok();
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
        page_cap: page_cap.and_then(NonZeroU32::new).ok_or("the page's cap")?,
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

/// The store retains the committed bump even if `Session::activate` or `Client::drop_checkpoint` returns `Err`.
pub(super) fn uncheckpointed(plan: &Plan, (store, marks): (&Behind, &Marks)) -> Result<(), String> {
    let shard = Shard::new(plan.shard).ok_or("the shard")?;
    let unopened = |error: std::io::Error| format!("the store's client: {error}");
    let log = marks.log().map_err(unopened)?;
    let mut client = Client::open(store.clone(), log).map_err(unopened)?;
    let refused = |step: &str, error: &dyn std::fmt::Debug| format!("{step}: {error:?}");
    let read = client.read::<ShardRecord>(Key::Shard(shard));
    let read = read.map_err(|error| refused("the shard record", &error))?;
    let named = read.value().checkpoint;
    let named = named.ok_or("the shard record names no checkpoint")?;
    let bumped = client.bump(&read).map_err(|error| refused("the bump", &error))?;
    let read = bumped.committed().clone();
    let session = crate::storage::Session::activate(bumped);
    let session = session.map_err(|error| refused("the session", &error))?;
    let dropped = client.drop_checkpoint(&read, &session, named);
    dropped.map(drop).map_err(|error| refused("the checkpoint's drop", &error))
}

/// One life of the product's owner. An owner of shared reach fences by reservations through a connector that takes no
/// admission; an owner of single reach is admitted ahead of its bump.
pub(super) fn life<'s, 'a, 'm, 'l, P, V, T>(
    parts: Parts<'_, 's, 'a, 'm, 'l, P, V, T>,
) -> Result<Life<T>, String>
where
    P: Platform + 'static,
    V: Device<'a, P> + 'a,
    T: Datagrams<'a>,
{
    parts.control.commanded();
    let (plan, storage, arena, device) = (parts.plan, parts.storage, parts.arena, parts.device);
    let (depth, grant) = (plan.product().depth(), plan.product().grant());
    let joined = Joined::default();
    let held = |disk: &V::Disk| {
        let ran = AttachShape::admit_serving(storage, arena, disk, depth, &grant).ok();
        let pairs = super::device::granted(disk.attach_facts()).map(|(_, queue)| queue.pairs);
        joined.ran.set(ran.zip(pairs));
        let states = states_seconds(plan.mapped().kind);
        let page = states.then(|| device.borrow().statistics(disk));
        joined.page.set(page.flatten());
    };
    if plan.reach() == Reach::Shared {
        let connect = || {
            let connected = device.borrow_mut().install(joined.role.get());
            connected.inspect(|(disk, _)| held(disk))
        };
        return lived(parts, (connect, None), &joined);
    }
    let single = Single {
        mapped: plan.mapped().clone(),
        admit: Box::new(move |reach| device.borrow_mut().admit(reach)) as Admit<'a>,
    };
    let connect = Admitted(|kept: Kept| {
        let connected = device.borrow_mut().connect(kept, arena);
        connected.inspect(|(disk, ..)| held(disk))
    });
    lived(parts, (connect, Some(single)), &joined)
}

fn lived<'s, 'a, 'm, 'l, P, V, T, C>(
    parts: Parts<'_, 's, 'a, 'm, 'l, P, V, T>,
    (connect, single): (C, Option<Single<'a>>),
    joined: &Joined,
) -> Result<Life<T>, String>
where
    P: Platform + 'static,
    V: Device<'a, P> + 'a,
    T: Datagrams<'a>,
    C: Connect<V::Disk>,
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
    let (gate, standby) = gates(&local)?;
    let (product, mapped) = (plan.product(), plan.mapped());
    let payload = product.layout().units * crate::storage::IO_UNIT as u64;
    super::seconds::payload_from(Some(payload));
    let volume = VolumeId::new(&mapped.volume).ok_or("the volume's ID names no record")?;
    let holder = Holder {
        volume,
        host: Host::new(HOST).ok_or("the host")?,
        instance: plan.config.attachment,
    };
    seeded(plan, (&store, &marks), &holder)?;
    let shard = Shard::new(plan.shard).ok_or("the shard")?;
    let unopened = |error: std::io::Error| format!("the store's client: {error}");
    let log = marks.log().map_err(unopened)?;
    let mut client = Client::open(store.clone(), log).map_err(unopened)?;
    let head = device.borrow().head();
    let inputs = match head {
        Some(slots) => {
            let places = (storage, mapped);
            crate::host::ranges::inputs(product, &mut client, (shard, holder), places, slots)?
        }
        None => product.inputs(shard, holder, (storage, Some(mapped))),
    };
    let inputs = inputs.ok_or("the reservation limits and the bounds disagree")?;
    let caps = plan.owner(storage)?;
    let keyed = PRINCIPALS.map(peer_key);
    let entries: Vec<KeyEntry<'_>> = (PRINCIPALS.iter().zip(&keyed))
        .map(|(&principal, key)| KeyEntry { principal, key })
        .collect();
    let link = Link::default();
    let unbound = |_: Host| None::<InstanceId>;
    let listed = |ms: u64, calls: &Calls| Listing {
        volume,
        attachment: holder.instance,
        ms,
        calls: Arc::clone(calls),
    };
    let calls = Calls::default();
    let (mut listing, mut refusals_of_fresh) = (listed(0, &Calls::default()), Refusals::default());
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
        super::seconds::turn(now);
        now
    };
    let vet = |client: &mut Client<Behind, FileLog>,
               named: Role,
               volume: &VolumeRecord,
               shard: &ShardRecord| {
        joined.role.set(Some(named));
        crate::host::ranges::vet(product, client, (named, local.lock.state_dir()), volume, shard)
    };
    let asked = (product.spdk().queue_pairs, product.body_check_cpus().len());
    let mut witness_us = || last.get();
    let mut persist = |_: AttachKey| Err::<LocalRecord, AdmissionError>(AdmissionError::Record);
    let mut attached = || false;
    let (mut opens, mut record, mut sink) = (Lines::default(), Lines::default(), Lines::default());
    let time = Source::host();
    let hosted = Hosted::read_at_once(clocks()?, platform, Box::new(BootClock::default()), *budget);
    let sessions = serde_json::json!({
        "request_slots": caps.request_slots,
        "peer_requests": caps.peer_requests,
        "peer_put_reserve": caps.peer_put_reserve,
        "puts": caps.put.puts,
        "peer_puts": caps.put.peer_puts,
        "peer_small_puts": caps.put.peer_small_puts,
        "window": caps.caps.window,
        "batch": caps.batch,
        "maintain_work": caps.maintain_work,
    });
    let state = local.lock.state_dir();
    let plane = Plane(Box::new(listed(plan.listing.0, &calls)));
    let serving = product.serving(plane, plan.config.periods, hosted);
    let defer_blocks = (serving.capture.as_ref()).map(|(.., pass)| pass.defer_blocks);
    let planned = stated(&product.shaped(), asked, defer_blocks);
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
        state,
        plane: &mut listing,
        refusals: &mut refusals_of_fresh,
        device: Fenced {
            connect,
            arena,
            clock: fencing,
            single,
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
        serving: Serving {
            status_us: Some(STATUS_US),
            ..serving
        },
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
    #[cfg(test)]
    let _polled = Polled::set();
    let began = monotonic_ns();
    let work = Cell::new(Work::default());
    let heavy = Cell::new(0_u64);
    let spans = RefCell::new(Vec::<[u64; 5]>::new());
    let mut span = [0_u64; 5];
    let hashed = RefCell::new(Vec::new());
    let mut hashed_before = (0_u64, 0_u64);
    let evictions = RefCell::new(Vec::new());
    let mut evicted_before = 0_u64;
    let mut rooted = false;
    let (passes, stood) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let driven = RefCell::new(Vec::new());
    let mut passed = Passed::default();
    let (rooms, mut room) = (RefCell::new(Vec::new()), Room::default());
    let waits = RefCell::new(Vec::new());
    let mut waits_before = 0_u64;
    let held = RefCell::new(Vec::new());
    let mut held_before = 0_u64;
    let drops = RefCell::new(Vec::new());
    let mut drops_before = [0_u64; DropReason::COUNT];
    let live_us = Cell::new(None::<u64>);
    let loaded = Cell::new(None::<[u64; 2]>);
    let opening = Cell::new("refused");
    let checkers = Cell::new(0_usize);
    let totals = RefCell::new(serde_json::Value::Null);
    let dutied = RefCell::new(String::new());
    let refused = RefCell::new(Vec::new());
    let seconds = RefCell::new(Vec::new());
    let journals = RefCell::new(Vec::new());
    let mut journal_began = serde_json::Value::Null;
    let mut sign = Sign {
        counts: [moved(), commands(), 0, 0],
        ..Sign::default()
    };
    let (mut mark, mut told, mut looked) = (began, 0_u64, 0_u64);
    let (mut made, mut left) = (0_u64, LeftOut::default());
    let lefts = RefCell::new(Vec::new());
    let (mut phase, mut before) = (0_u32, [0_u64; REFUSALS.len()]);
    let reports = RefCell::new(Reports::default());
    let held_back = RefCell::new(None::<HeldBack>);
    let stopped = Cell::new(None::<Result<(), String>>);
    let returned = RefCell::new(None::<T>);
    let ending = std::thread::scope(|threads| {
        let lane = |client: &mut Option<Client<Behind, FileLog>>| {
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
            // This owner runs under no supervisor that keeps a restart's request to retire: its intake
            // refuses, and the request comes back in the incarnation's end, which this caller does not
            // read.
            (vet, lane, opened, |_: crate::host::incarnation::Retiring| false),
            |owner: &mut Owner<'_, '_, '_, P, V::Disk, T>,
             duties: &Duties<'_, Behind, FileLog, P>,
             now: u64| {
                let done = monotonic_ns();
                let mut counted = work.get();
                if counted.turns == 0 {
                    live_us.set(Some(done.saturating_sub(began) / 1_000));
                    checkers.set(owner.body_check_threads());
                    let pool = owner.storage().pool_report().and_then(|pool| pool.ledger);
                    let held = pool.map(|pool| pool.slots.resident as u64);
                    let put = owner.recovery_report().warm.installed;
                    loaded.set(held.map(|held| [held, put]));
                    held_back.replace(joined.page.take().map(HeldBack::over));
                    control.live.store(true, Ordering::Release);
                }
                let roots = owner.volume_format_id().zip(owner.volume_disk());
                if let Some((format, disk)) = roots.filter(|_| !rooted) {
                    rooted = true;
                    device.borrow_mut().rooted(format, disk);
                }
                let mut works = sign.works(duties, counts(owner, moved()));
                if owner.window_basis() == Some(Basis::Report) {
                    let mut reports = reports.borrow_mut();
                    let before = (reports.counts.submitted, reports.ended());
                    let read = (owner.authority_report_counts(), owner.serving_window().0);
                    reports.seen(read, now, || owner.authority_refusal());
                    works |= before != (reports.counts.submitted, reports.ended());
                }
                if let Some(held_back) = held_back.borrow_mut().as_mut() {
                    works |= held_back.look(now);
                }
                let turn_ns = done.saturating_sub(mark).saturating_sub(made);
                counted.turns += 1;
                if works {
                    counted.worked += 1;
                    counted.busy_ns += turn_ns;
                } else {
                    left.take(turn_ns);
                }
                let mut records = false;
                let pass = duties.passes();
                passed.turned(pass, done / 1_000);
                let asked = control.phase.load(Ordering::Acquire);
                let read = (asked != phase).then(|| journal(owner, duties.open()));
                if let Some((open, free, logged)) = read.filter(|(.., logged)| logged["unread"] != BUSY)
                {
                    records = true;
                    let spent = [
                        counted.busy_ns,
                        heavy.get(),
                        counted.worked,
                        done,
                        counted.turns,
                    ];
                    let after = refusals(owner);
                    control.journal.store(open, Ordering::Release);
                    if phase != 0 {
                        let at = phase as usize - 1;
                        let ends = serde_json::json!({"begin": journal_began.take(), "end": logged.clone()});
                        placed(at, ends, &mut journals.borrow_mut());
                        let ended = super::seconds::end();
                        let stated = ended.iter().map(|second| second.stated());
                        placed(at, stated.collect(), &mut seconds.borrow_mut());
                        placed(at, commands_stated(), &mut driven.borrow_mut());
                        placed(at, since(&before, &after), &mut refused.borrow_mut());
                        placed(at, left.stated(), &mut lefts.borrow_mut());
                        let mut spans = spans.borrow_mut();
                        spans.resize(at, [0; 5]);
                        spans.push(std::array::from_fn(|at| spent[at].saturating_sub(span[at])));
                    }
                    (span, left) = (spent, LeftOut::default());
                    let (tag, crc) = owner.hits_hashed();
                    if phase != 0 {
                        let share = serde_json::json!({
                            "tag": tag.saturating_sub(hashed_before.0),
                            "crc": crc.saturating_sub(hashed_before.1),
                        });
                        placed(phase as usize - 1, share, &mut hashed.borrow_mut());
                        let evicted = owner.report().maintenance_evicted;
                        let share = evicted.saturating_sub(evicted_before);
                        placed(
                            phase as usize - 1,
                            share.into(),
                            &mut evictions.borrow_mut(),
                        );
                        evicted_before = evicted;
                    }
                    let puts = owner.put_report();
                    let (waited, without) = (puts.record_waits, puts.command_waits);
                    if phase != 0 {
                        let share = waited.saturating_sub(waits_before);
                        placed(phase as usize - 1, share.into(), &mut waits.borrow_mut());
                        let share = without.saturating_sub(held_before);
                        placed(phase as usize - 1, share.into(), &mut held.borrow_mut());
                    }
                    (waits_before, held_before) = (waited, without);
                    let dropped = owner.report().dropped_by;
                    if phase != 0 {
                        let grown = DROPS.iter().filter_map(|&reason| {
                            let at = reason as usize;
                            let more = dropped[at].saturating_sub(drops_before[at]);
                            (more > 0).then(|| (format!("{reason:?}"), more.into()))
                        });
                        let grown: serde_json::Map<String, serde_json::Value> = grown.collect();
                        placed(phase as usize - 1, grown.into(), &mut drops.borrow_mut());
                    }
                    drops_before = dropped;
                    hashed_before = (tag, crc);
                    let span = passed.closed();
                    let least = room.closed(free);
                    if phase != 0 {
                        placed(phase as usize - 1, least, &mut rooms.borrow_mut());
                        placed(phase as usize - 1, span, &mut passes.borrow_mut());
                        placed(phase as usize - 1, standing(owner), &mut stood.borrow_mut());
                    }
                    if asked != 0 {
                        super::seconds::begin();
                    }
                    if let Some(held_back) = held_back.borrow_mut().as_mut() {
                        held_back.begins(asked);
                    }
                    (phase, before, journal_began) = (asked, after, logged);
                    control.taken.store(asked, Ordering::Release);
                }
                if now.saturating_sub(looked) >= LOOK_US {
                    (looked, records) = (now, true);
                    if let Ok(read) = owner.storage().with_suffix(|log| free(log)) {
                        room.looked(read);
                    }
                    if !control.journal.load(Ordering::Relaxed) {
                        let (open, ..) = journal(owner, duties.open());
                        control.journal.store(open, Ordering::Release);
                    }
                }
                if cfg!(test) {
                    let commands = owner.put_report().write_commands;
                    control.written.store(commands, Ordering::Release);
                }
                if control.looks.load(Ordering::Acquire) {
                    let evicts = owner.report().maintenance_evicted > 0;
                    control.evicts.store(evicts, Ordering::Release);
                    control.looks.store(false, Ordering::Release);
                }
                #[cfg(test)]
                if control.asked.load(Ordering::Acquire) {
                    let owed = owed(owner, duties.lane().is_idle());
                    let settled = owed.is_empty();
                    *control.owed.lock().unwrap_or_else(PoisonError::into_inner) = owed;
                    control.stop.fetch_or(settled, Ordering::AcqRel);
                }
                let killed = control.fault.load(Ordering::Acquire);
                let stopping = killed || control.stop.load(Ordering::Acquire);
                if stopping || now.saturating_sub(told) >= 1_000_000 {
                    (told, records) = (now, true);
                    let (base, serve) = (owner.report(), owner.serve_report());
                    let (volume, put) = (owner.volume_report(), owner.put_report());
                    *totals.borrow_mut() = serde_json::json!({
                        "received": base.received,
                        "run_fragments": base.run_fragments,
                        "sent": base.sent,
                        "requests": serve.requests,
                        "completed": serve.completed,
                        "published": put.published,
                        "reads_submitted": volume.reads_submitted,
                        "writes_submitted": volume.writes_submitted,
                        "writes_done": volume.writes_done,
                        "maintained": base.maintained,
                        "evicted": base.maintenance_evicted,
                    });
                    let (open, _, logged) = journal(owner, duties.open());
                    control.journal.store(open, Ordering::Release);
                    *dutied.borrow_mut() = logged.to_string();
                }
                made = match records {
                    true => monotonic_ns().saturating_sub(done),
                    false => 0,
                };
                heavy.set(heavy.get() + made);
                let exit = killed.then(|| Exit::Fault(KILLED.to_owned()));
                counted.wall_ns = done.saturating_sub(began);
                work.set(counted);
                mark = done;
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
                    // A connect that refused kept no controller: what it opened it stopped, and the device's own
                    // record says where such a stop stayed unproven. What is left is the controller that stands
                    // attached ahead of the records.
                    Held::Transport(transport) | Held::Refused(transport) => {
                        (device.untaken(), Some(transport))
                    }
                    // The frame that unwound dropped the driver: nothing is left to keep, and the mark alone says that
                    // no stop of it is proven.
                    Held::Unwound(transport) => {
                        device.contain(());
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
    if phase != 0 {
        let ended = super::seconds::end();
        let stated = ended.iter().map(|second| second.stated());
        placed(
            phase as usize - 1,
            stated.collect(),
            &mut seconds.borrow_mut(),
        );
        placed(
            phase as usize - 1,
            commands_stated(),
            &mut driven.borrow_mut(),
        );
    }
    let stopped = stopped.take().unwrap_or(Ok(()));
    let mut work = work.get();
    let reading = reading_ns();
    let phase_work = (spans.take().into_iter().zip(lefts.take())).map(
        |([busy, heavy, worked, wall, turns], left)| {
            let read = worked.saturating_mul(reading);
            serde_json::json!({
                "busy_ns": busy.saturating_sub(read),
                "own_ns": heavy + read,
                "wall_ns": wall,
                "turns": turns,
                "worked": worked,
                "left_out": left,
            })
        },
    );
    let phase_work = phase_work.collect();
    let read = work.worked.saturating_mul(reading);
    work.own_ns = heavy.get() + read;
    work.busy_ns = work.busy_ns.saturating_sub(read);
    let timed = store.timed();
    let ran = joined
        .ran
        .get()
        .map(|(ran, pairs)| stated(&ran, (pairs, checkers.get()), defer_blocks));
    let mut lines = opens.0;
    lines.extend(record.0);
    lines.extend(sink.0);
    let listings = calls.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let seats = &plan.seats;
    let (backing, page) = (
        product.backing()?,
        product.dataplane().arena.hugepage.bytes(),
    );
    let page = u64::try_from(page).map_err(|_| "the page's bytes pass u64")?;
    let rates = (plan
        .config
        .volume_iops
        .zip(plan.config.volume_bytes_per_sec))
    .map(|(operations, bytes)| serde_json::json!({"operations": operations, "bytes_per_s": bytes}));
    let report = Report {
        owner_code: OWNER_CODE,
        card: LEFT_OUT,
        network: LEFT_OUT,
        store_ms: timed.map_or(plan.store_ms, |(_, p50, _)| u64::from(p50 + 500) / 1_000),
        store: serde_json::json!({
            "asked_ms": plan.store_ms,
            "calls": timed.map_or(0, |(calls, ..)| calls),
            "p50_us": timed.map_or(0, |(_, p50, _)| p50),
            "least_us": timed.map_or(0, |(.., least)| least),
        }),
        listing_ms: plan.listing.0,
        listings: serde_json::json!({
            "every_ms": plan.listing.1 / 1_000,
            "calls": listings.0,
            "spans_ns": listings.1,
        }),
        clock: "the caller's",
        start_order: START_ORDER,
        start: opening.get(),
        live_us: live_us.get(),
        loaded: loaded.get(),
        closed_cleanly: matches!(exit, Exit::Stopped) && stopped.is_ok(),
        ended_by: format!("{exit:?}"),
        stopped,
        selected: ran.as_ref() == Some(&planned),
        plan: planned,
        ran: ran.unwrap_or_else(|| serde_json::json!({})),
        sessions,
        seats: serde_json::json!({
            "owner": seats.owner,
            "checks": product.body_check_cpus(),
            "lane_and_recovery": seats.recovery.cpus().collect::<Vec<_>>(),
            "peers": seats.peers,
            "peers_run": seats.form.word(),
            "watcher": seats.watch.seat(seats.form, &seats.peers),
            "laid_lines": seats.lines.word(),
            "changed_byte": seats.changes,
            "large_prepares": seats.prepares.word(),
            "ttl_s": seats.ttl_ms / 1000,
            "node": seats.node,
        }),
        work,
        work_sign: WORK_SIGN,
        generator_ppm: work.generator_ppm(),
        totals: totals.take(),
        owner_refused: refused.take(),
        phase_work,
        hits_hashed: hashed.take(),
        evicted: evictions.take(),
        record_waits: waits.take(),
        command_waits: held.take(),
        journal_least_room: rooms.take(),
        dropped_by: drops.take(),
        passes: passes.take(),
        stood: stood.take(),
        commands: driven.take(),
        arena_bytes: backing,
        hugepages: serde_json::json!({"page_bytes": page, "pages": backing.div_ceil(page)}),
        engine_bytes: plan.config.engine_bytes,
        keys_max: plan.config.keys_max,
        slots: product.layout().entries,
        depth: product.depth(),
        volume_rates: serde_json::json!(rates),
        reservation_reports: match plan.reach() {
            Reach::Shared => reports.take().stated(&plan.config.bounds),
            Reach::Instance | Reach::Attached => serde_json::Value::Null,
        },
        held_back: serde_json::json!(held_back.take().map(HeldBack::stated)),
        drive_seconds: seconds.take(),
        journal_from: "the owner",
        journal: journals.take(),
        duties: dutied.take(),
        lines,
    };
    Ok(Life { report, transport })
}

pub(super) struct Card {
    rings: Arc<Rings>,
    wires: SyncSender<Wire>,
}

impl Card {
    /// The card's stand-in, the peer's end of its rings, and the wire that the owner's start sends once.
    pub(super) fn laid(plan: &Plan) -> (Self, Far, Receiver<Wire>) {
        let rings = Rings::new(plan.rx_ring(), TX_RING);
        let (wires, wired) = sync_channel(1);
        let far = Far::over(Arc::clone(&rings));
        (Self { rings, wires }, far, wired)
    }

    pub(super) fn open<'a>(&self, wire: Wire) -> Result<Memory<'a>, String> {
        let sent = self.wires.try_send(wire);
        sent.map_err(|_| "the peer took no wire".to_owned())?;
        Ok(Memory::over(Arc::clone(&self.rings)))
    }

    pub(super) fn moved(&self) -> u64 {
        self.rings.moved()
    }

    /// Closes the rings of a life that has ended and says whether its peers left the owner's buffers.
    #[cfg(any(test, kestrike_lab))]
    pub(super) fn shut(&self) -> bool {
        self.rings.shut()
    }

    pub(super) fn close(transport: Option<Memory<'_>>) -> Result<(), String> {
        transport.map_or_else(
            || Err("the owner kept its transport".to_owned()),
            Memory::stop,
        )
    }
}

pub(super) struct Custody<'e, 'l> {
    pub env: &'e Environment,
    pub lock: &'l crate::bind::OwnerLock,
    pub host: &'e crate::bind::Host,
    pub metadata: &'e dyn Metadata,
    pub bytes: u64,
    pub clock: Provider,
}

pub(super) struct Driven {
    pub report: Result<Report, String>,
    pub started: Vec<DmaReport>,
    pub unstopped: bool,
}

const TEARDOWN: Duration = Duration::from_secs(30);

/// The custody of one life's driver, over the native layer `N`.
pub(super) struct Drive<'r, 'e, 'l, N: Native = Spdk> {
    pub(super) host: &'r crate::bind::Host,
    pub(super) lock: &'l crate::bind::OwnerLock,
    pub(super) metadata: &'r dyn Metadata,
    pub(super) registration: Option<ArenaRegistration<'e>>,
    pub(super) config: SpdkConfig,
    pub(super) limits: ReservationLimits,
    pub(super) bytes: u64,
    pub(super) started: Vec<DmaReport>,
    pub(super) refused: Option<String>,
    pub(super) unstopped: bool,
    /// The controller of a volume that several hosts reach, from its attach until a connect or a stop takes it.
    #[cfg(any(test, kestrike_lab))]
    pub(super) withheld: Option<withheld::Pending<'l, N>>,
    #[cfg(not(any(test, kestrike_lab)))]
    withheld: std::marker::PhantomData<N>,
}

impl<'e, 'l, N: Native> Drive<'_, 'e, 'l, N> {
    fn halt(&mut self, mut disk: SpdkDisk<'l, N>) -> Result<(), Cut> {
        let halted = (|| {
            let start = std::time::Instant::now();
            while disk.quiesce() != QuiesceStatus::Stopped {
                if start.elapsed() >= PATIENCE {
                    return Err(Cut::new("driver-stop"));
                }
            }
            let stopped = disk.stop_proof().ok_or_else(|| Cut::new("stop-proof"))?;
            let undone = self.undone(stopped)?;
            disk.detach(&undone).map_err(|_| Cut::new("detach"))
        })();
        self.unstopped |= halted.is_err();
        halted
    }

    fn undone(&mut self, stopped: DeviceStopped) -> Result<Unregistered<'e>, Cut> {
        let taken = self.registration.take();
        let mut registration = taken.ok_or_else(|| Cut::new("registration"))?;
        registration
            .device_stopped(stopped)
            .inspect_err(|error| noted("device-stopped", error))
            .map_err(|_| Cut::new("device-stopped"))?;
        let watchdog = Watchdog::arm(TEARDOWN, Arc::new(Unreachable));
        let watchdog = watchdog.map_err(|_| Cut::new("watchdog"))?;
        registration
            .unregister(&watchdog)
            .inspect_err(|retained| noted("unregister", &retained.error))
            .map_err(|_| Cut::new("unregister"))
    }

    fn capped(
        &mut self,
        disk: SpdkDisk<'l, N>,
    ) -> Result<Capped<SpdkDisk<'l, N>>, ConnectError<Capped<SpdkDisk<'l, N>>>> {
        Capped::new(disk, self.bytes).map_err(|(error, disk)| {
            self.refused = Some(format!("cap: {error:?}"));
            let _ = self.halt(disk);
            ConnectError::Attach(SpdkAttachError::Connect)
        })
    }

    /// Attaches the controller under the claim of the bound instance, with no authority and the medium withheld, and
    /// verifies the arena's registration under it. It stands ahead of the owner's records and sends the volume no
    /// reservation command, no read and no write.
    #[cfg(any(test, kestrike_lab))]
    pub(super) fn attach(&mut self, mappings: &Mappings) -> Result<(), String> {
        let entry = mappings
            .nvme
            .as_ref()
            .ok_or("the mappings record no volume")?;
        let claim = BoundClaim::acquire(self.host, entry, mappings.marks.nvme);
        let claim = claim.map_err(|error| format!("the bound claim: {error:?}"))?;
        let registration = self.registration.as_mut().ok_or("no registration")?;
        let claimed = (self.limits, claim);
        let (host, lock, config) = (self.host, self.lock, self.config);
        let attached =
            withheld::Pending::attach(host, lock, registration, config, mappings, claimed);
        let attached = attached.map_err(|error| format!("the withheld attach: {error:?}"))?;
        let pending = self.withheld.insert(attached);
        let unverified = |error| format!("the arena's registration: {error:?}");
        registration.map().map_err(unverified)?;
        self.started
            .push(registration.verify().map_err(unverified)?);
        let checked = pending.check(registration);
        checked.map_err(|error| format!("the verified registration: {error:?}"))
    }

    #[cfg(not(any(test, kestrike_lab)))]
    fn attach(&mut self, _: &Mappings) -> Result<(), String> {
        Err(UNSTARTED.to_owned())
    }

    pub(super) fn finish(&mut self) -> Result<(), String> {
        self.finish_by(|| Watchdog::arm(TEARDOWN, Arc::new(Unreachable)))
    }

    /// [`Self::finish`] under the watchdog that `arm` starts. Where none starts, the registration is not undone, so the
    /// mark holds the release back, and the registration and its arena stay until the process ends. The mark is no
    /// proof that the controller is enabled: it is set here also behind an attach that was refused ahead of its
    /// connect, or whose controller was refused its configuration and then proven disabled and detached.
    pub(super) fn finish_by(
        &mut self,
        arm: impl FnOnce() -> std::io::Result<Watchdog>,
    ) -> Result<(), String> {
        let _ = Device::<LinuxPlatform>::untaken(self);
        if self.unstopped {
            return Err("a driver's stop is unproven".to_owned());
        }
        let Some(registration) = self.registration.take() else {
            return Ok(());
        };
        let watchdog = match arm() {
            Ok(watchdog) => watchdog,
            Err(error) => {
                Device::<LinuxPlatform>::contain(self, registration);
                return Err(format!("watchdog {:?}", error.kind()));
            }
        };
        let undone = registration.unregister(&watchdog);
        undone.map(drop).map_err(|retained| {
            noted("unregister", &retained.error);
            self.unstopped = true;
            "the arena's registration stayed".to_owned()
        })
    }
}

impl<'a, 'l, N: Native> Device<'a, LinuxPlatform> for Drive<'_, '_, 'l, N> {
    type Disk = Capped<SpdkDisk<'l, N>>;

    fn statistics(&self, disk: &Self::Disk) -> Option<StatisticsHandle> {
        Some(disk.inner().statistics())
    }

    fn admit(&mut self, reach: Reach) -> Result<FreshAdmission, SpdkAttachError> {
        admit_fresh(self.host, self.lock, self.metadata, self.config, reach)
            .inspect_err(|refusal| noted("admission", refusal))
    }

    fn connect(
        &mut self,
        kept: Kept,
        _: &'a BufferArena<LinuxPlatform>,
    ) -> SingleConnected<Capped<SpdkDisk<'l, N>>> {
        let Some(registration) = self.registration.as_mut() else {
            return Err(unauthorized(AdmissionError::Binding));
        };
        let (host, lock, limits) = (self.host, self.lock, self.limits);
        let connected: SingleConnected<SpdkDisk<'l, N>> = match kept {
            Kept::Admission(admitted) => {
                let entry = admitted.entry();
                let reach = identity_reach(entry.kind, entry.pci);
                let metadata = self.metadata;
                connect_single_fresh(host, lock, metadata, registration, admitted, reach, limits)
            }
            Kept::Built(entry) => {
                let reach = identity_reach(entry.kind, entry.pci);
                let Ok(record) = LocalSource::local(lock) else {
                    return Err(unauthorized(AdmissionError::Record));
                };
                let held = (record, reach, &entry);
                connect_single_restart(host, lock, registration, self.config, held, limits)
            }
        };
        let (disk, pair, compared) = match connected {
            Ok(connected) => connected,
            Err(ConnectError::Attach(error)) => {
                noted("attach", &error);
                self.refused = Some(format!("attach: {error:?}"));
                return Err(ConnectError::Attach(error));
            }
            Err(ConnectError::Controller(disk)) => {
                self.refused = Some("the controller's readiness sample failed".to_owned());
                let _ = self.halt(*disk);
                return Err(ConnectError::Attach(SpdkAttachError::Connect));
            }
            Err(ConnectError::Unready(disk, unready)) => {
                noted("ready", &unready);
                self.refused = Some(format!("ready: {unready:?}"));
                let _ = self.halt(*disk);
                return Err(ConnectError::Attach(SpdkAttachError::Connect));
            }
        };
        if let Some(registration) = &self.registration {
            self.started.push(registration.report());
        }
        Ok((self.capped(disk)?, pair, compared))
    }

    #[cfg(any(test, kestrike_lab))]
    fn install(&mut self, role: Option<Role>) -> Connected<Capped<SpdkDisk<'l, N>>> {
        let record = match role {
            Some(Role::Fresh) => None,
            _ => match LocalSource::local(self.lock) {
                Ok(record) => Some(record),
                Err(_) => return Err(unauthorized(AdmissionError::Record)),
            },
        };
        let (Some(pending), Some(registration)) = (self.withheld.take(), &self.registration) else {
            return Err(unauthorized(AdmissionError::Binding));
        };
        let connected = match record {
            None => pending.install_fresh(self.metadata, registration),
            Some(record) => pending.install_restart(registration, record),
        };
        match connected {
            Ok((disk, pair)) => Ok((self.capped(disk)?, pair)),
            Err(ConnectError::Attach(error)) => {
                noted("attach", &error);
                self.refused = Some(format!("attach: {error:?}"));
                Err(ConnectError::Attach(error))
            }
            Err(ConnectError::Controller(disk)) => {
                self.refused = Some("the controller's readiness sample failed".to_owned());
                Err(ConnectError::Controller(Box::new(self.capped(*disk)?)))
            }
            Err(ConnectError::Unready(disk, unready)) => {
                noted("install", &unready);
                self.refused = Some(format!("install: {unready:?}"));
                Err(ConnectError::Unready(
                    Box::new(self.capped(*disk)?),
                    unready,
                ))
            }
        }
    }

    #[cfg(any(test, kestrike_lab))]
    fn untaken(&mut self) -> Result<(), Cut> {
        let Some(pending) = self.withheld.take() else {
            return Ok(());
        };
        let halted = match withheld::Handed::Pending(pending).stop(PATIENCE) {
            Err(unproven) => {
                let cut = Cut::new(unproven.cause.to_string());
                std::mem::forget(unproven);
                Err(cut)
            }
            Ok(mut stopped) => (stopped.proof().ok_or_else(|| Cut::new("stop-proof")))
                .and_then(|proof| self.undone(proof))
                .and_then(|undone| stopped.detach(&undone).map_err(|_| Cut::new("detach"))),
        };
        self.unstopped |= halted.is_err();
        halted
    }

    fn stop(&mut self, disk: Capped<SpdkDisk<'l, N>>) -> Result<(), Cut> {
        self.halt(disk.into_inner())
    }

    fn contain<T>(&mut self, held: T) {
        self.unstopped = true;
        std::mem::forget(held);
    }
}

fn apart(seats: &Seats, checks: &[usize]) -> Result<usize, String> {
    let owner = seats.owner.ok_or("seats: the owner has no processor")? as usize;
    let shared = |cpu: usize| checks.contains(&cpu) || seats.recovery.contains(cpu);
    if let Some(cpu) = checks.iter().find(|cpu| seats.recovery.contains(**cpu)) {
        return Err(format!(
            "seats: processor {cpu} is a check's and the lane's"
        ));
    }
    if seats.recovery.is_empty() || seats.peers.is_empty() {
        return Err("seats: no processor is left for the lane or the peer".to_owned());
    }
    if shared(owner) || seats.peers.contains(&owner) {
        return Err(format!(
            "seats: processor {owner} is the owner's and another thread's"
        ));
    }
    if let Watch::At(cpu) = seats.watch
        && (shared(cpu) || cpu == owner || seats.peers.contains(&cpu))
    {
        return Err(format!(
            "seats: processor {cpu} is the watcher's and another thread's"
        ));
    }
    match seats.peers.iter().find(|cpu| shared(**cpu)) {
        Some(cpu) => Err(format!(
            "seats: processor {cpu} is a peer's and another thread's"
        )),
        None => Ok(owner),
    }
}

fn released(arena: BufferArena<LinuxPlatform>) -> Result<(), String> {
    match arena.release() {
        Ok(crate::storage::Released::Complete) => Ok(()),
        Ok(partial) => {
            noted("arena", &partial);
            Err("the product's arena stayed held".to_owned())
        }
        Err(blocked) => {
            noted("arena", &blocked);
            Err("the product's arena stayed held".to_owned())
        }
    }
}

pub(super) fn drive(
    custody: &Custody<'_, '_>,
    plan: &Plan,
    (store, marks): (&Behind, &Marks),
    card: &Card,
    control: &Control,
    incarnation: u64,
) -> Driven {
    let (mut started, mut unstopped) = (Vec::new(), false);
    let report = driven(
        custody,
        plan,
        (store, marks),
        card,
        (control, incarnation),
        (&mut started, &mut unstopped),
    );
    Driven {
        report,
        started,
        unstopped,
    }
}

fn driven(
    custody: &Custody<'_, '_>,
    plan: &Plan,
    (store, marks): (&Behind, &Marks),
    card: &Card,
    (control, incarnation): (&Control, u64),
    (started, unstopped): (&mut Vec<DmaReport>, &mut bool),
) -> Result<Report, String> {
    let owner = apart(plan.seats(), plan.product().body_check_cpus())?;
    super::seconds::times_reads(plan.mapped().kind != DeviceKind::Nvme);
    let seat =
        CpuSet::from_cpus(&[owner]).ok_or("seats: the owner's processor is beyond the mask")?;
    match seat.seat_current() {
        Ok(None) => {}
        Ok(Some(error)) | Err(error) => return Err(format!("seats: the owner's seat: {error}")),
    }
    let (lock, host, metadata) = (custody.lock, custody.host, custody.metadata);
    let record = LocalSource::local(lock).map_err(|error| {
        format!(
            "the host-local record: {error:?}: lay it with the gated prepare of the device's kind"
        )
    })?;
    let storage = plan.storage(LinuxPlatform)?;
    let mut budget = plan.budget();
    let arena = plan.arena(LinuxPlatform, &mut budget)?;
    let policy = DmaPolicy {
        allow_no_iommu: no_iommu_allowed(),
    };
    control.commanded();
    let registered = ArenaRegistration::register(custody.env, &arena, policy);
    let registration = match registered {
        Ok(registration) => registration,
        Err(error) => {
            noted("register", &error);
            if error.retained {
                *unstopped = true;
                std::mem::forget(arena);
            }
            return Err("registration".to_owned());
        }
    };
    let (lived, mut drive) = {
        let view = plan.view(&arena);
        let fencing = BootClock::default();
        let device = RefCell::new(Drive::<Spdk> {
            host,
            lock,
            metadata,
            registration: Some(registration),
            config: plan.product().spdk(),
            limits: plan.limits(),
            bytes: custody.bytes,
            started: Vec::new(),
            refused: None,
            unstopped: false,
            withheld: Default::default(),
        });
        let attached = match plan.reach() {
            Reach::Shared => (lock.mappings())
                .map_err(|error| format!("the mappings: {error:?}"))
                .and_then(|mappings| device.borrow_mut().attach(&mappings)),
            Reach::Instance | Reach::Attached => Ok(()),
        };
        let opened = plan.wire(&storage).and_then(|wire| card.open(wire));
        let unstopped = || false;
        let mut clocks = || -> Result<Box<dyn PhysicalClock>, String> {
            match custody.clock {
                Provider::Segment => super::binding::segment(&unstopped),
                Provider::Scripted => {
                    Ok(crate::storage::portable::scripted::ScriptedClock::trusted())
                }
            }
        };
        let lived = view.and_then(|view| {
            attached?;
            let transport = opened?;
            let moved = || card.moved();
            life(Parts {
                plan,
                storage: &storage,
                arena: &arena,
                view: &view,
                fencing: &fencing,
                budget: &mut budget,
                device: &device,
                transport,
                moved: &moved,
                store: store.clone(),
                marks: marks.clone(),
                local: FreshRecords {
                    lock,
                    host,
                    metadata,
                    binding: record.binding().clone(),
                    key: record.pair().key,
                },
                clocks: &mut clocks,
                platform: LinuxPlatform,
                control,
                incarnation,
            })
        });
        let lived =
            lived.and_then(|lived: Life<_>| Card::close(lived.transport).map(|()| lived.report));
        (lived, device.into_inner())
    };
    started.append(&mut drive.started);
    let finished = drive.finish();
    let refused = drive.refused.take();
    if drive.unstopped {
        *unstopped = true;
        std::mem::forget((arena, storage));
        let why = finished.err().unwrap_or_default();
        return Err(format!("the driver's stop is unproven: {why}"));
    }
    released(arena)?;
    finished?;
    let mut report = lived.map_err(|why| match &refused {
        Some(refused) => format!("{why}; the connect: {refused}"),
        None => why,
    })?;
    if let Some(refused) = refused {
        report.lines.push(format!("the connect: {refused}"));
    }
    report.clock = match custody.clock {
        Provider::Segment => "segment",
        Provider::Scripted => "scripted",
    };
    Ok(report)
}
}
