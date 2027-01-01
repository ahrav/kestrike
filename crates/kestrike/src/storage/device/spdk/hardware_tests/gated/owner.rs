//! The module runs one cache-owner tenure on a cell rig.
//!
//! Invariants:
//!
//! - CAP-RETURNS: On a clean stop, the rig receives the capped driver back from [`Inside`] and calls `stop_driver`
//!   once.
//! - BOUND-BEFORE-WRITE: The tenure writes a store record or starts a driver only after the adapter confirms that
//!   the rig's device is the volume the host-local record binds, the host-local record holds the caller's whole
//!   pair, the adapter's driver issues as that pair, the store stands outside a published retirement and the storage
//!   over the layout to be seeded initializes.
//! - PAIR-BEFORE-CONNECT: The connect hands out the rig's driver only when the host-local record holds the caller's
//!   whole pair and the adapter's driver issues as that pair.
//! - FENCE-BEFORE-MEDIUM: The tenure's first medium command follows its fence. Over a volume that two hosts reach,
//!   the connect takes the fencer's driver
//!   from [`Inside::gated`], and the device adapter's driver admits reads and writes at the gate pass for its own
//!   pair.
//! - SEED-ONCE: The owner seeds an empty store with shard and volume records and refuses a half-seeded store.
//! - TURNS-HAND-OFF: A serving turn delegates the open's record writes to a writer thread and polls for the write
//!   result.
//! - DRAIN-BEFORE-STOP: A clean stop requires zero in-flight operations and an idle suffix.
//! - READY-BEFORE-OPEN: The serving loop waits for the operations' session to read `Active` and their shard route
//!   to read `Bound` before submitting the open record.
//! - FALLBACK: The gated tenure runs through [`incarnate`], which settles a bring-up that ended short of `Live`
//!   with one call of the cold fallback.
//! - NAMESPACE-FIRST: A tenure calls [`time_namespace::check`] on its source ahead of its preflight, its clock
//!   readings and its store requests. A refusal ends the tenure with the refusal's text as its code.
//! - LINE-BEHIND-CHANNEL: Where the start's words arm the endings record, a serving turn appends and syncs the
//!   line of each fill and invalidation it settled at its end, behind the channel's turn; a turn that returns
//!   the operations' fault writes the line of an end its poll had decided, with no reply. Each such line holds
//!   the owner's turn for its append and its sync, and the tenure's first for the file's creation with its
//!   directory's sync: the state directory's file system sets their length and nothing bounds it, so an armed
//!   tenure's statuses and times are taken under that load. A record that latched changes no reply and no
//!   turn; its cause is told once, behind the serving.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};
use std::time::Duration;

use serde_json::{Value, json};

use super::super::super::disk::SpdkDisk;
use super::super::Unreachable;
use super::super::cell::binding::{WAITS, ended_code, retire_code};
use super::super::cell::cap::Capped;
use super::super::cell::channel::{Desk, Server, Stamp};
use super::super::cell::commands::{self, Put, told};
use super::super::cell::device::{Spdk, asked_of, granted, no_iommu_allowed, noted, queued};
use super::super::cell::exercise::{
    CHECKPOINT_US_PER_LIMIT_S, DRAIN_US_PER_LIMIT_S, held, ordinals, record_name,
};
use super::super::cell::inputs::Base;
use super::super::cell::measure::Stopped;
use super::super::cell::ops::{Ops, Outcome};
use super::super::cell::owner::{CellRig, Cut, FORM, MARKED, Opened, Refused, Shape, variant};
use super::super::cell::shape::Planner;
use super::super::cell::state;
use super::clock::{self, Provider, Source};
use super::endings;
use super::ops::{Memory, Wire};
use super::pass::{Loaded, Named};
use super::relay::Relayed;
use super::replayed::Replayed;
use super::sizing::{self, INTERVALS, Pattern, Sized, Wide};
use super::successor::{Stated, Taking};
use crate::bind::FreshRecords;
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::InstanceId;
use crate::failover::bounds::Bounds;
use crate::failover::evidence::Pair;
use crate::failover::fresh::Refusals;
use crate::failover::poll::Holder;
use crate::failover::reconcile::{ReconcileError, Reconciler, StandbyGate};
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    Ancestry, AttachmentEvent, CoveragePage, CreationSource, ERA, EXECUTION, EventKind, Execution,
    Layout, Lineage, NamedCheckpoint, Namespace, Reach, ShardRecord, VolumeId, VolumeRecord,
    VolumeState,
};
use crate::failover::report::{Ended, RecoveryRefusal, RecoveryStatus};
use crate::failover::restart::LocalSource;
use crate::failover::single_reach::SingleReachCheck;
use crate::host::cause::Cause;
use crate::host::duties::{Open, Periods, STATUS_US};
use crate::host::fallback::Fallback;
use crate::host::fencer::{Admitted, Connect, Kept};
use crate::host::incarnation::{
    self, Announce, Composition, Device, Fell, Held, Opening, Point, Single, incarnate,
};
use crate::host::link::Status;
use crate::host::recover::Role;
use crate::host::serve::{Attachment, Endpoint};
use crate::host::{Exit, HostGate, Inputs, Lane, Refusal, Rerun, time_namespace};
use crate::native::{ArenaRegistration, DmaPolicy, Watchdog};
use crate::net::link::Faults;
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration, session_of};
use crate::net::{Keys, OwnerConfig, PacketPool};
use crate::storage::checkpoint::SuffixBounds;
use crate::storage::device::ShapeHeld;
use crate::storage::device::spdk::connect::{
    Compared, ConnectError, FreshAdmission, SingleConnected, admit_fresh, connect_single_fresh,
    connect_single_restart,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::recovery::suffix::SuffixLimits;
use crate::storage::store::{Client, ITEM_LIMIT, Key, Store, StoreError, WatermarkLog};
use crate::storage::{
    AttachShape, BootClock, BufferArena, CaptureConfig, CommandTable, Disk, DomainReport,
    EngineBudget, IO_UNIT, OpenReason, PoolKind, ReservationLimits, ServingAuthority, ServingClock,
    SpdkAttachError, Storage,
};

const START_FORM: u64 = 3;
pub(crate) const WHY: &str = "the fixture owner is the measured command's executor and the only form the start \
                              commit can build; the gated owner runs the cache's own sequences for the other exercises";
const PLAYED: [&str; 1] = ["attachment-listing"];
/// The start record includes `RESTART_PLAYED` in `played` when `Attacher::Rig` supplies the driver for a single-host restart.
pub(crate) const RESTART_PLAYED: &str = "restart-attach";
pub(crate) const RESTART_REFUSED: &str = "the cache's restart attach refused the device";
pub(crate) const FRESH_REFUSED: &str = "the cache's fresh attach refused the device";
pub(crate) const SHAPE_REFUSED: &str = "attach-shape";
const WORDS: (&str, &str) = ("gated", "store");
pub(crate) const WINDOW_US: u64 = 10_000_000;
pub(crate) const REPORT_PERIOD_US: u64 = 100_000;
const VIEW_US: u64 = 50_000;
const LISTING_US: u64 = 1_000_000;
const STORE_DEADLINE_US: u64 = 5_000;
const LISTING_DEADLINE_US: u64 = 5_000;
pub(crate) const TIME_CEILING_NS: u64 = 1_000_000;
const PACED_UNIT_NS: u64 = 100_000;
/// The least report and preempt timeout the tenure admits, in microseconds of the turn clock. A tenure over a driver
/// whose limits fall below that minimum returns a `bounds` refusal before writing to the store.
pub(crate) const DEADLINE_FLOOR_US: u64 = 100_000;

pub(super) const CAPTURE: CaptureConfig = CaptureConfig {
    n_max: sizing::CAPTURE_SLOTS,
    slot_bound: sizing::CAPTURE_SLOTS,
    byte_trigger: u64::MAX,
    time_ceiling_ns: TIME_CEILING_NS,
    paced_unit_ns: PACED_UNIT_NS,
    fast_unit_ns: PACED_UNIT_NS,
    decision_ns: 1,
    max_removals_per_second: 1,
    q_cap: 1 << 12,
    extent_words: 1 << 12,
};

type Domain = Box<dyn FnMut(Option<DomainReport>)>;

thread_local! {
    pub(super) static WRITER_REFUSED: Cell<bool> = const { Cell::new(false) };
    pub(super) static WIRE_REFUSED: Cell<bool> = const { Cell::new(false) };
    /// Makes the next store lane's start fail, behind the reading its closure took ahead of that start.
    pub(super) static LANE_REFUSED: Cell<bool> = const { Cell::new(false) };
    /// The store lanes that started on this thread.
    pub(super) static LANE_STARTS: Cell<u32> = const { Cell::new(0) };
    /// The workers of a watch that tenures of this thread started.
    pub(super) static WATCH_WORKERS: Cell<u32> = const { Cell::new(0) };
    /// The readings the clock closure took on this thread while a bring-up ran over its issued storage. The last
    /// of a bring-up that reached `Live` is the reading of the turn that took the owner there.
    pub(super) static BRINGING: Cell<u32> = const { Cell::new(0) };
    /// Makes the next accepted tenure lose the store client its incarnation returned, which is what a store lane
    /// whose end unwound leaves.
    pub(super) static LANE_END_UNWOUND: Cell<bool> = const { Cell::new(false) };
    pub(super) static LANE_ENDS: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    pub(super) static DOMAIN: RefCell<Option<Domain>> = const { RefCell::new(None) };
    pub(super) static SERVICING: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    pub(super) static UNBROUGHT: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    /// A tenure runs the hook after `prepared` returns `Ok`.
    pub(super) static PREPARED: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    /// A tenure runs the hook at the start of its vetting step.
    pub(super) static VETTING: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    /// A tenure runs the hook at each call of its park, ahead of the park's store of the halt flag.
    pub(super) static PARKING: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    /// `HANDED` holds the final status the gated owner last took from its link's cell behind a completed hand-over on
    /// this thread.
    pub(super) static HANDED: Cell<Option<crate::host::link::Status>> = const { Cell::new(None) };
    /// For the gated owner's last incarnation on this thread that ended, `PARKED` pairs the park's exit (`None`
    /// if the incarnation ran no park) with the status in the link's cell when the incarnation returned. An
    /// incarnation that waits, and a tenure that ends ahead of its incarnation, leave it as it was.
    pub(super) static PARKED: Cell<Option<(Option<Exit>, Option<Status>)>> = const { Cell::new(None) };
    pub(super) static UNBROUGHT_EXIT: Cell<Option<Exit>> = const { Cell::new(None) };
}

pub(crate) const BOUNDS: SuffixBounds = SuffixBounds {
    limits: SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 64,
        rest_ns: 50_000_000,
    },
    step: 64,
    margin: 32,
};

/// `Inside` adapts the rig's capped driver for the cache and reports the reservation pair, volume binding, and stop
/// status.
pub(crate) trait Inside<'a, R: CellRig<'a>> {
    type Inner: Disk;

    /// Both timeouts are microseconds of the turn clock.
    fn limits(&self) -> ReservationLimits;

    /// `issued` returns the pair under which the driver from `wrap(self.gated(rig)?, caller)` issues reservation
    /// commands. The device adapter reads it from `rig`.
    fn issued(&self, rig: &R, caller: Pair) -> Pair;

    /// `gated` starts the fresh driver of `rig` that the connect hands to the fencer. The device adapter starts it
    /// under the rig's medium gate, where the driver admits reads and writes at the gate pass for its own pair.
    fn gated(&mut self, rig: &mut R) -> Result<R::Disk, Refused>;

    /// `binds` returns `Ok(())` when it verifies that `rig`'s device matches `local`'s bound volume. On failure, it
    /// returns the reason in `Err`.
    fn binds(&self, rig: &R, local: &FreshRecords<'_>) -> Result<(), String>;

    /// `unproven` returns true when `rig` records a driver stop it could not prove.
    fn unproven(&self, rig: &R) -> bool;

    fn wrap(&mut self, capped: R::Disk, pair: Pair) -> Capped<Self::Inner>;

    fn unwrap(&mut self, disk: Capped<Self::Inner>) -> R::Disk;

    fn single<'s>(
        &self,
        _rig: &R,
        _local: &FreshRecords<'s>,
    ) -> Result<Option<Single<'s>>, String> {
        Ok(None)
    }

    fn fresh(
        &mut self,
        rig: &mut R,
        local: &FreshRecords<'_>,
        admitted: Admitting,
        storage: &Stored,
    ) -> Result<(R::Disk, Attacher), Refused>;

    fn restart(
        &mut self,
        rig: &mut R,
        _local: &FreshRecords<'_>,
        _held: Restarting<'_>,
        _storage: &Stored,
    ) -> Result<(R::Disk, Attacher), Refused> {
        self.gated(rig).map(|disk| (disk, Attacher::Rig))
    }

    /// `laid` tells the adapter the layout of the volume record that the tenure's sizing read, once,
    /// ahead of the tenure's first driver. The device adapter takes nothing from it.
    fn laid(&mut self, _layout: &Layout) {}

    /// The rig stops the driver that `returned` yields in `Ok`, and contains the table it yields in `Err`.
    /// The tenure passes the `Opening::Refused` cause in `_refused`, or `None` otherwise.
    #[expect(
        clippy::result_large_err,
        reason = "an outstanding table comes back by value for the rig to contain"
    )]
    fn returned(
        &mut self,
        disk: Relayed<Self::Inner>,
        _refused: Option<&Cause>,
    ) -> Result<Relayed<Self::Inner>, CommandTable<'a, Self::Inner>> {
        Ok(disk)
    }
}

/// The device rig's adapter hands the rig's capped driver to the cache unchanged. `spare` is the count of queue
/// slots its driver starts with beside the rig's table depth, for commands that the cache's table does not issue.
pub(crate) struct Direct {
    limits: ReservationLimits,
    spare: u16,
}

pub(crate) enum Attacher {
    Rig,
    Cache(Compared),
}

impl Attacher {
    fn compared(self) -> Compared {
        match self {
            Self::Rig => Compared::assumed(),
            Self::Cache(compared) => compared,
        }
    }
}

pub(crate) type Restarting<'r> = (LocalRecord, Reach, &'r crate::bind::NvmeBinding);

pub(crate) type Admitting = (FreshAdmission, Reach);

pub(crate) type Stored = Storage<TestPlatform>;

impl Direct {
    pub(crate) fn new(limits: ReservationLimits) -> Self {
        Self::sparing(limits, 0)
    }

    pub(crate) fn sparing(limits: ReservationLimits, spare: u16) -> Self {
        Self { limits, spare }
    }
}

pub(crate) fn limits() -> Result<ReservationLimits, Refused> {
    let timeout = DEADLINE_FLOOR_US.saturating_mul(10);
    ReservationLimits::new(2, 2, timeout, timeout)
        .map_err(|error| Refused::because("limits", format!("{error:?}")))
}

impl<'a, 'l> Inside<'a, Spdk<'a, 'l>> for Direct {
    type Inner = SpdkDisk<'l>;

    fn limits(&self) -> ReservationLimits {
        self.limits
    }

    fn issued(&self, rig: &Spdk<'a, 'l>, _: Pair) -> Pair {
        rig.pair
    }

    fn gated(&mut self, rig: &mut Spdk<'a, 'l>) -> Result<Capped<SpdkDisk<'l>>, Refused> {
        let depth = rig.depth;
        rig.depth = depth.saturating_add(self.spare);
        let started = rig.start_gated();
        rig.depth = depth;
        started
    }

    /// `binds` returns `Ok(())` when the rig attaches through `local`'s owner lock and that lock's mappings name
    /// `local`'s instance and volume.
    fn binds(&self, rig: &Spdk<'a, 'l>, local: &FreshRecords<'_>) -> Result<(), String> {
        if !std::ptr::eq(&rig.lock.0, local.lock) {
            return Err("the rig attaches through another owner lock".to_owned());
        }
        let mappings = (rig.lock.0.mappings()).map_err(|error| format!("mappings {error:?}"))?;
        let volume = mappings.nvme.as_ref().map(|nvme| nvme.volume.as_str());
        if mappings.instance != local.binding.instance || volume != Some(&local.binding.volume) {
            return Err(format!(
                "the locked mappings name instance {} and volume {volume:?}",
                mappings.instance
            ));
        }
        Ok(())
    }

    fn unproven(&self, rig: &Spdk<'a, 'l>) -> bool {
        !rig.idle()
    }

    fn wrap(&mut self, capped: Capped<SpdkDisk<'l>>, _: Pair) -> Capped<SpdkDisk<'l>> {
        capped
    }

    fn unwrap(&mut self, disk: Capped<SpdkDisk<'l>>) -> Capped<SpdkDisk<'l>> {
        disk
    }

    fn single<'s>(
        &self,
        rig: &Spdk<'a, 'l>,
        local: &FreshRecords<'s>,
    ) -> Result<Option<Single<'s>>, String> {
        let mappings = (rig.lock.0.mappings()).map_err(|error| format!("mappings {error:?}"))?;
        let alone = |mapped: &crate::bind::NvmeBinding| {
            crate::bind::identity_reach(mapped.kind, mapped.pci) != Reach::Shared
        };
        let mapped = mappings.nvme.filter(alone);
        Ok(mapped.map(|mapped| admitting(mapped, local, rig.depth)))
    }

    fn fresh(
        &mut self,
        rig: &mut Spdk<'a, 'l>,
        local: &FreshRecords<'_>,
        (admitted, reach): Admitting,
        storage: &Stored,
    ) -> Result<(Capped<SpdkDisk<'l>>, Attacher), Refused> {
        let (limits, metadata) = (self.limits, local.metadata);
        let started = connected(rig, FRESH_REFUSED, |host, lock, registration| {
            connect_single_fresh(host, lock, metadata, registration, admitted, reach, limits)
        });
        shaped(rig, started?, storage)
    }

    fn restart(
        &mut self,
        rig: &mut Spdk<'a, 'l>,
        _: &FreshRecords<'_>,
        held: Restarting<'_>,
        storage: &Stored,
    ) -> Result<(Capped<SpdkDisk<'l>>, Attacher), Refused> {
        let pairs = AttachShape::queue_pairs(held.2.kind);
        let (limits, config) = (self.limits, asked_of(rig.depth, Some(pairs)));
        let started = connected(rig, RESTART_REFUSED, |host, lock, registration| {
            connect_single_restart(host, lock, registration, config, held, limits)
        });
        shaped(rig, started?, storage)
    }
}

pub(crate) fn admitting<'s>(
    mapped: crate::bind::NvmeBinding,
    local: &FreshRecords<'s>,
    depth: u16,
) -> Single<'s> {
    let (host, lock, metadata) = (local.host, local.lock, local.metadata);
    let config = asked_of(depth, Some(AttachShape::queue_pairs(mapped.kind)));
    let admit = Box::new(move |reach| {
        admit_fresh(host, lock, metadata, config, reach)
            .inspect_err(|refusal| noted("admission", refusal))
    });
    Single { mapped, admit }
}

const TEARDOWN: Duration = Duration::from_secs(30);

fn connected<'a, 'l>(
    rig: &mut Spdk<'a, 'l>,
    refusing: &str,
    connect: impl FnOnce(
        &crate::bind::Host,
        &'l crate::bind::OwnerLock,
        &mut ArenaRegistration<'a>,
    ) -> SingleConnected<SpdkDisk<'l>>,
) -> Result<(Capped<SpdkDisk<'l>>, Attacher), Refused> {
    let policy = DmaPolicy {
        allow_no_iommu: no_iommu_allowed(),
    };
    let registered = ArenaRegistration::register(rig.env, rig.arena, policy);
    let mut registration = registered.map_err(|error| {
        noted("register", &error);
        rig.unstopped |= error.retained;
        Refused::new("registration")
    })?;
    let lock: &'l crate::bind::OwnerLock = &rig.lock.0;
    let ended = match connect(&rig.host.0, lock, &mut registration) {
        Ok((disk, _, compared)) => {
            rig.started.push(registration.report());
            Ok((disk, compared))
        }
        Err(ConnectError::Attach(error)) => {
            noted("attach", &error);
            let undone = (Watchdog::arm(TEARDOWN, Arc::new(Unreachable)).ok())
                .and_then(|watchdog| registration.unregister(&watchdog).ok());
            rig.unstopped |= undone.is_none();
            return Err(Refused {
                reason: Some(format!("{refusing}: {error:?}")),
                ..Refused::new(variant(&error))
            });
        }
        Err(ConnectError::Controller(disk)) => Err((*disk, Refused::new("controller"))),
        Err(ConnectError::Unready(disk, unready)) => {
            noted("ready", &unready);
            Err((*disk, Refused::new(variant(&unready))))
        }
    };
    rig.registration = Some(registration);
    let (disk, compared) = match ended {
        Ok(connected) => connected,
        Err((disk, refused)) => return Err(halted(rig, disk, refused)),
    };
    match Capped::new(disk, rig.bytes) {
        Ok(capped) => Ok((capped, Attacher::Cache(compared))),
        Err((error, disk)) => Err(halted(rig, disk, Refused::new(variant(&error)))),
    }
}

/// `halted` rounds capacity down to a multiple of `IO_UNIT` because `stop_driver` takes a `Capped` driver.
fn halted<'l>(rig: &mut Spdk<'_, 'l>, disk: SpdkDisk<'l>, refused: Refused) -> Refused {
    let capacity = disk.geometry().capacity;
    match Capped::new(disk, capacity - capacity % IO_UNIT as u64) {
        Ok(whole) => refused.behind(rig.stop_driver(whole)),
        Err(_) => {
            rig.unstopped = true;
            refused.behind(Err(Cut::unproven("driver-stop")))
        }
    }
}

pub(crate) fn shaped<'a, R: CellRig<'a>>(
    rig: &mut R,
    (disk, attacher): (R::Disk, Attacher),
    storage: &Stored,
) -> Result<(R::Disk, Attacher), Refused> {
    let depth = rig.planner().table_depth;
    let held = ShapeHeld::of(storage, rig.arena());
    let kind = disk.attach_facts().map(|facts| facts.kind);
    let driver = (disk.geometry(), disk.reservation_limits());
    match AttachShape::admit_derived(&held, driver, kind, depth, &sizing::grant()) {
        Ok(_) => Ok((disk, attacher)),
        Err(refusal) => {
            let refused = Refused {
                reason: Some(format!("{refusal:?}")),
                ..Refused::new(SHAPE_REFUSED)
            };
            Err(refused.behind(rig.stop_driver(disk)))
        }
    }
}

pub(crate) fn admitted(authority: &ServingAuthority, pair: Pair) -> Result<Pair, Refused> {
    match crate::storage::gate_fixture::fenced_pair(authority) {
        Some(fenced) if fenced == pair => Ok(pair),
        _ => Err(Refused::new("pair")),
    }
}

/// A `Publisher` writes a named record in the supplied directory using the given `Put` form. The gated tenure
/// calls `Publisher` on its own thread or its scoped writer thread, passing `/proc/thread-self/fd/<fd>` for the
/// directory its owner lock holds.
pub(crate) type Publisher<'p> = dyn Fn(&Path, &str, &[u8], Put) -> io::Result<()> + Sync + 'p;

pub(crate) type Started<D> = Result<(D, Pair, Attacher), ConnectError<D>>;

pub(crate) trait Reaching {
    fn connector<'c, D: 'c>(
        connect: impl FnOnce(Option<Kept>) -> Started<D> + 'c,
    ) -> impl Connect<D> + 'c;
}

pub(crate) struct Networked;

pub(crate) struct Alone;

impl Reaching for Networked {
    fn connector<'c, D: 'c>(
        connect: impl FnOnce(Option<Kept>) -> Started<D> + 'c,
    ) -> impl Connect<D> + 'c {
        move || connect(None).map(|(disk, pair, _)| (disk, pair))
    }
}

impl Reaching for Alone {
    fn connector<'c, D: 'c>(
        connect: impl FnOnce(Option<Kept>) -> Started<D> + 'c,
    ) -> impl Connect<D> + 'c {
        Admitted(move |kept| {
            connect(Some(kept)).map(|(disk, pair, attacher)| (disk, pair, attacher.compared()))
        })
    }
}

/// `boot_ticks` reads `CLOCK_BOOTTIME` in nanoseconds.
pub(crate) fn boot_ticks() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_BOOTTIME)
}

pub(crate) fn boot_clock() -> Box<dyn ServingClock> {
    Box::new(BootClock::default())
}

pub(crate) struct Gated<'g> {
    pub(crate) ordinal: u64,
    pub(crate) pair: Pair,
    pub(crate) local: FreshRecords<'g>,
    /// The exercise's shape beside the PUT width of the tenure's workload, which the sizing, the arena's check and the endpoint read the PUT cap from.
    pub(crate) shape: &'g Wide<'g>,
    pub(crate) pattern: Pattern,
    pub(crate) seed: u64,
    /// The exercise's key count, which the start's record states beside `seed`.
    pub(crate) keys: u64,
    /// When `requested` is set, the owner closes request intake, drains pending work, then sets `stop`.
    pub(crate) requested: &'g AtomicBool,
    pub(crate) stop: &'g AtomicBool,
    /// The unit's live stop: whether a stop of the unit is asked at the call. The tenure's tick copies it into
    /// `requested`, and a hold of the tenure's watch reads it at its decision, behind that tick.
    pub(crate) stop_asked: &'g dyn Fn() -> bool,
    /// The command's limit in seconds, which sets the drain window and the checkpoint deadline.
    pub(crate) limit_s: u64,
    pub(crate) patience_us: u64,
    pub(crate) ceiling_ns: u64,
    /// The serving turn calls `opened` when the open record's writer reports success and the socket listens.
    pub(crate) opened: &'g dyn Fn(),
    /// The serving turn takes requests from the socket only while `intake` returns true.
    pub(crate) intake: &'g dyn Fn() -> bool,
    pub(crate) ticks_ns: &'g dyn Fn() -> Option<u64>,
    pub(crate) serving_clock: &'g dyn Fn() -> Box<dyn ServingClock>,
    pub(crate) clock_us: &'g dyn Fn() -> Option<u64>,
    pub(crate) timed: &'g dyn Fn() -> bool,
    pub(crate) time: &'g time_namespace::Source<'g>,
    pub(crate) publish: &'g Publisher<'g>,
    pub(crate) launch: Option<String>,
    /// The creator of the file of the tenure's endings record, where the start's words arm that record.
    /// `None` leaves it off: the serving turn then builds no line and creates no file.
    pub(crate) endings: Option<&'g endings::Create<'g>>,
    pub(crate) successor: Option<&'g Taking>,
    pub(crate) clock: Source<'g>,
}

impl Gated<'_> {
    /// Whether the unit's stop is asked, or a stop of the tenure is requested or raised, at the call. It reads
    /// the unit's live stop first, so that read is taken at every call.
    pub(super) fn stopped(&self) -> bool {
        let asked = (self.stop_asked)();
        asked || self.requested.load(Ordering::Acquire) || self.stop.load(Ordering::Acquire)
    }
}

#[derive(Debug)]
pub(crate) struct Tenured {
    pub(crate) open: Opened,
    pub(crate) code: String,
    pub(crate) reason: Option<String>,
    pub(crate) ended: Option<String>,
    pub(crate) stopped: Stopped,
    pub(crate) installed: u64,
    pub(crate) record: Recorded,
    pub(crate) start_unsettled: bool,
}

/// The state of `cell-open.<ordinal>` when the tenure returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Recorded {
    /// The line that matches `Tenured::open` stands.
    Written,
    /// The refused line is unconfirmed at the record name. The name may hold another writer's entry, or this
    /// writer's accepted line if byte-checked removal fails. In that case, the record can read `cold` or `warm`
    /// beside `Opened::Refused`. A failed directory sync behind the link can leave the refused line there unsynced.
    /// An accepted open reads `Unresolved` where the record name holds other bytes at the tenure's return.
    Unresolved,
}

struct Ending {
    code: String,
    reason: Option<String>,
    stopped: Stopped,
    record: Option<String>,
    fallback: Option<&'static str>,
}

impl Ending {
    fn clean(code: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            reason: None,
            stopped: Stopped::Clean,
            record: None,
            fallback: None,
        }
    }

    fn named(code: &str) -> impl FnOnce(String) -> Self {
        move |reason| Self {
            reason: Some(reason),
            ..Self::clean(code)
        }
    }

    fn behind(code: impl Into<String>, stop: Result<(), Cut>) -> Self {
        Self {
            stopped: stopped(stop),
            ..Self::clean(code)
        }
    }
}

fn stopped(stop: Result<(), Cut>) -> Stopped {
    match stop {
        Ok(()) => Stopped::Clean,
        Err(cut) if cut.unproven => Stopped::Unproven(cut.what),
        Err(cut) => Stopped::Unfinished(cut.what),
    }
}

fn record_error(error: &io::Error) -> String {
    format!("open record {:?}", error.kind())
}

pub(super) struct Turns<'r, 'm, R> {
    rig: &'r RefCell<&'m mut R>,
    platform: &'r TestPlatform,
    ticks_ns: &'r dyn Fn() -> Option<u64>,
    patience: u64,
    last: Cell<u64>,
    failed: Cell<bool>,
    stop: &'r AtomicBool,
}

impl<'r, 'm, 'a, R: CellRig<'a>> Turns<'r, 'm, R> {
    pub(super) fn new(
        rig: &'r RefCell<&'m mut R>,
        platform: &'r TestPlatform,
        ticks_ns: &'r dyn Fn() -> Option<u64>,
        patience: u64,
        stop: &'r AtomicBool,
    ) -> Self {
        Self {
            rig,
            platform,
            ticks_ns,
            patience,
            last: Cell::new(0),
            failed: Cell::new(false),
            stop,
        }
    }

    pub(super) fn read(&self) -> Option<u64> {
        if let Ok(mut rig) = self.rig.try_borrow_mut() {
            SERVICING.with(|servicing| {
                if let Some(servicing) = servicing.borrow_mut().as_mut() {
                    servicing();
                }
            });
            rig.service();
        }
        let sample = match self.failed.get() {
            true => None,
            false => crate::storage::contain(self.ticks_ns).unwrap_or(None),
        };
        let Some(ticks) = sample else {
            self.failed.set(true);
            self.stop.store(true, Ordering::Release);
            let past = (self.last.get())
                .saturating_add(self.patience)
                .saturating_add(1);
            self.last.set(past);
            return None;
        };
        self.platform.ticks(&[Some(ticks)]);
        let now = (ticks / 1_000).max(self.last.get());
        self.last.set(now);
        Some(now)
    }

    pub(super) fn now(&self) -> u64 {
        self.read().unwrap_or_else(|| self.last.get())
    }

    pub(super) fn failed(&self) -> bool {
        self.failed.get()
    }
}

impl<'a, R: CellRig<'a>> ServingClock for Turns<'_, '_, R> {
    fn now_us(&self) -> Option<u64> {
        self.read()
    }
}

struct Scope<'d> {
    /// `dir` is the `/proc/thread-self/fd/<fd>` path of the directory descriptor `gated.local.lock` holds for the
    /// whole tenure. A name under `dir` resolves in the held directory, whatever the state path names, when the
    /// resolving thread can follow the link under `/proc/thread-self/fd` and holds the descriptor at that number.
    /// The tenure's thread and the scoped `open-record-writer` thread share the descriptor table that the lookup
    /// reads.
    dir: PathBuf,
    run: String,
    cycle: u64,
    ordinal: u64,
    /// The exercise's seed and key count, which the start's record states.
    pattern: (u64, u64),
    publish: &'d Publisher<'d>,
    launch: Option<String>,
    clock: Provider,
    /// `kept` latches when a start-record publish fails with an entry at the staging name. While that entry stands,
    /// `written` returns `AlreadyExists` before calling the publisher on a later start-record attempt.
    kept: AtomicBool,
    taken: AtomicBool,
    unsettled: AtomicBool,
    /// `accepted` sets `foreign` when `state::replaced` or `state::foreign_staging` matches the publication error, or
    /// when `failed.foreign` is true.
    foreign: AtomicBool,
    spared: AtomicBool,
    /// `offered` holds the accepted line and the spare from the start of `accepted`.
    offered: OnceLock<(String, String)>,
    read: OnceLock<(u64, u64)>,
    restart_played: AtomicBool,
    /// Each successful connect replaces `queue`, so subsequent start records report the latest driver's queue grant.
    queue: Mutex<Value>,
    /// The time ceiling of the tenure's capture policy, in nanoseconds of the turn clock.
    ceiling_ns: u64,
    /// What the first serving turn read of the recovery of a restart that opened warm, and null for every other
    /// accepted open: the entries that its load installed, those that its conversion omitted, and the suffix records
    /// that the recovery read whole ([`Replayed`]).
    recovered: OnceLock<Value>,
}

impl Scope<'_> {
    fn written(&self, name: &str, bytes: &[u8], form: Put) -> io::Result<()> {
        let start = name == self.start_name();
        if start && self.taken.load(Ordering::Acquire) {
            return Err(state::another(&self.dir, name));
        }
        if start && self.kept.load(Ordering::Acquire) && state::staged(&self.dir, name) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let publish = || (self.publish)(&self.dir, name, bytes, form);
        let written =
            crate::storage::contain(publish).unwrap_or_else(|_| Err(io::ErrorKind::Other.into()));
        if start && written.as_ref().is_err_and(state::replaced) {
            self.taken.store(true, Ordering::Release);
        }
        if start && written.is_err() && state::staged(&self.dir, name) {
            self.kept.store(true, Ordering::Release);
        }
        if start {
            self.unsettled.store(written.is_err(), Ordering::Release);
        }
        written
    }

    fn failure(&self, name: &str, error: &io::Error) -> String {
        let start = name == self.start_name();
        let why = match start {
            true => format!("start record {:?}", error.kind()),
            false => record_error(error),
        };
        match start && self.kept.load(Ordering::Acquire) && state::staged(&self.dir, name) {
            true => {
                format!("{why}; {name} left unwritten: another entry stands at its staging name")
            }
            false => why,
        }
    }

    fn start_name(&self) -> String {
        format!("cell-gated.{}", self.ordinal)
    }

    /// Writes the start's record. `first` is what the start read of its first Publish: `None` ahead of it, and
    /// behind it the turn that read it committed, where a turn read it. The object that states it takes its cause
    /// word from `named`, which `checkpoint_named` states, so one record's two members cannot disagree.
    fn start(
        &self,
        named: bool,
        seeded: &[String],
        first: Option<Option<u64>>,
    ) -> Result<(), String> {
        let restart = (self.restart_played.load(Ordering::Acquire)).then_some(RESTART_PLAYED);
        let played: Vec<&str> = PLAYED.into_iter().chain(restart).collect();
        let queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        let value = json!({
            "form": START_FORM,
            "run": self.run,
            "cycle": self.cycle,
            "ordinal": self.ordinal,
            "owner": WORDS.0,
            "why": WHY,
            "checkpoint_named": named,
            "seeded": seeded,
            "played": played,
            "first_publish": first.map(|turn_us| first_publish(named, turn_us)),
            "seed": self.pattern.0,
            "keys": self.pattern.1,
            "queue": *queue,
            "ceiling_ns": self.ceiling_ns,
            "recovery": self.recovered.get(),
        });
        drop(queue);
        let name = self.start_name();
        (self.written(&name, format!("{value}\n").as_bytes(), Put::Replacing))
            .map_err(|error| self.failure(&name, &error))
    }

    fn name(&self) -> String {
        format!("cell-open.{}", self.ordinal)
    }

    fn succeeded(&self, line: Option<&str>) -> Result<(), String> {
        let Some(line) = line else {
            return Ok(());
        };
        let name = super::successor::record_name(self.ordinal);
        (self.written(&name, line.as_bytes(), Put::Replacing))
            .map_err(|error| format!("successor record {:?}", error.kind()))
    }

    /// Writes the record of the checkpoint that the start's warm load was given, ahead of the open record: an
    /// accepted open stands beside it. An entry that stands at its name stays, and no open is accepted beside it.
    fn loaded(&self, open: Opened, checkpoint: Option<Named>) -> Result<(), String> {
        if open == Opened::Warm && checkpoint.is_none() {
            return Err("loaded record: a warm open names no checkpoint".to_owned());
        }
        let of = (self.run.as_str(), self.cycle, self.ordinal);
        let (name, line) = Loaded::of(of, checkpoint);
        (self.written(&name, line.as_bytes(), Put::First))
            .map_err(|error| format!("loaded record {:?}", error.kind()))
    }

    fn line(
        &self,
        open: Opened,
        code: &str,
        session: Option<(u64, u64)>,
        fallback: Option<&str>,
        stated: Option<&clock::Stated>,
    ) -> String {
        let mut value = json!({
            "open": open.word(),
            "reason_code": code,
            "format_version": crate::storage::recovery::BLOCK_VERSION,
            "generation": session.map(|(generation, _)| generation),
            "session": session.map(|(_, session)| session),
            "owner_file": false,
            "fallback": fallback,
            "authority": WORDS.0,
            "coverage": WORDS.1,
            "form": FORM,
            "run": self.run,
            "cycle": self.cycle,
            "ordinal": self.ordinal,
        });
        if let Some(launch) = &self.launch {
            value["launch"] = launch.clone().into();
        }
        if let Some((clock, load)) = self.clock.members(open, stated) {
            (value["clock"], value["load"]) = (clock, load);
        }
        format!("{value}\n")
    }

    fn accepted(
        &self,
        open: Opened,
        code: &str,
        session: (u64, u64),
        stated: &clock::Stated,
    ) -> Result<(), String> {
        let line = self.line(open, code, Some(session), None, Some(stated));
        let spare = self.line(Opened::Refused, "record", None, None, None);
        let (line, spare) = self.offered.get_or_init(|| (line, spare));
        let mut publish =
            |_: &Path, name: &str, bytes: &[u8], form: Put| self.written(name, bytes, form);
        let mut notes = Vec::new();
        let (name, published) = (self.name(), (line.as_str(), spare.as_str()));
        commands::published(&self.dir, &name, published, &mut publish, &mut notes).map_err(
            |failed| {
                self.spared.store(failed.spared, Ordering::Release);
                let error = failed.error;
                if failed.foreign || state::replaced(&error) || state::foreign_staging(&error) {
                    self.foreign.store(true, Ordering::Release);
                }
                let why = self.failure(&name, &error);
                (notes.iter()).fold(why, |why, note| format!("{why}, {note}"))
            },
        )
    }

    /// `refused` links its line at the record name through `state::lodged`, which preserves any existing entry.
    /// When `offered` is set and `foreign` is clear, `refused` attempts to reclaim its own record before the link: it
    /// removes the entry only if its bytes match the accepted line or, when `spared` is set, the spare. The returned
    /// note includes the removal error kind when removal fails.
    fn refused(&self, code: &str, fallback: Option<&str>) -> (Recorded, Option<String>) {
        let name = self.name();
        let read = self.read.get().copied();
        let line = self.line(Opened::Refused, code, read, fallback, None);
        let stays = format!("{name} holds another writer's entry, which stays");
        let reclaimed = (self.offered.get()).filter(|_| !self.foreign.load(Ordering::Acquire));
        let removal = reclaimed.and_then(|(accepted, spare)| {
            let spared = self.spared.load(Ordering::Acquire);
            let own = |bytes: &[u8]| {
                bytes == accepted.as_bytes() || (spared && bytes == spare.as_bytes())
            };
            let removed = state::remove_read(&self.dir, &name, state::TEXT_LIMIT, own);
            removed
                .err()
                .map(|kept| format!("{name}'s removal {:?}", kept.kind()))
        });
        match state::lodged(&self.dir, &name, line.as_bytes()) {
            Ok(true) => {
                let (record, note) = self.stands(&line);
                (record, joined(removal, note))
            }
            Ok(false) => {
                // With a line offered, `Ok(false)` establishes only that the link found an existing entry. The
                // entry's publisher remains unknown.
                let found = match self.offered.get() {
                    Some(_) => {
                        format!("{name} holds an entry of no confirmed publication, which stays")
                    }
                    None => stays,
                };
                (Recorded::Unresolved, Some(removal.unwrap_or(found)))
            }
            Err(error) if state::replaced(&error) => {
                (Recorded::Unresolved, joined(removal, Some(stays)))
            }
            Err(error) => (
                Recorded::Unresolved,
                joined(removal, Some(record_error(&error))),
            ),
        }
    }

    fn stands(&self, line: &str) -> (Recorded, Option<String>) {
        let name = self.name();
        match state::read_bounded(&self.dir, &name, state::TEXT_LIMIT) {
            Ok(Some(bytes)) if bytes.len() <= state::TEXT_LIMIT && bytes == line.as_bytes() => {
                (Recorded::Written, None)
            }
            Ok(Some(_)) => {
                let stays = format!("{name} holds another writer's entry, which stays");
                (Recorded::Unresolved, Some(stays))
            }
            Ok(None) => (Recorded::Unresolved, Some(format!("{name} is absent"))),
            Err(error) => (Recorded::Unresolved, Some(record_error(&error))),
        }
    }

    /// A readable start record for the same run and cycle establishes an earlier start if its ordinal is below
    /// `self.ordinal`.
    fn started_earlier(&self) -> bool {
        let base = Base {
            run: self.run.clone(),
            cycle: self.cycle,
            ..super::authority::based(PathBuf::new())
        };
        let earlier = ordinals(&self.dir, WORDS.0).unwrap_or_default();
        (earlier.into_iter())
            .filter(|ordinal| *ordinal < self.ordinal)
            .any(|ordinal| matches!(held(&self.dir, WORDS.0, ordinal, &base), Ok(Some(_))))
    }

    fn stated(&self, status: &Status, ended: bool) {
        let name = record_name(super::status::STATUS, self.ordinal);
        let of = (self.run.as_str(), self.cycle, self.ordinal);
        let written = super::status::kept((status, ended), of)
            .map_err(|error| format!("{error:?}"))
            .and_then(|line| {
                (self.written(&name, line.as_bytes(), Put::Replacing))
                    .map_err(|error| record_error(&error))
            });
        if let Err(why) = written {
            told(format_args!("{name}: {why}"));
        }
    }

    fn noted(&self, record: &ShardRecord) {
        let generation = record.generation.get();
        let session = (u32::try_from(generation).ok())
            .zip(record.attempts.checked_mul(2))
            .map(|(generation, epoch)| session_of(generation, epoch))
            .filter(|session| crate::storage::recovery::Session::is_activated(*session));
        if let Some(session) = session {
            let _ = self.read.set((generation, session));
        }
    }
}

fn store_code(error: &StoreError) -> String {
    format!("StoreError::{}", variant(error))
}

/// The code of an exit: the name of its report label behind `Exit::`, with its refusal behind `Exit::Refused` and
/// its kind behind `Exit::Rerun`, so an ending that this code names tells one refusal from another and one rerun
/// from another.
fn exit_code(exit: &Exit) -> String {
    match exit {
        Exit::Refused(refusal) => format!("{} {refusal:?}", ended_code(Ended::Refused)),
        Exit::Rerun(rerun) => format!("{} {rerun:?}", ended_code(Ended::Rerun)),
        exit => ended_code(Ended::from(exit)),
    }
}

fn looked_code(held: &crate::storage::Unwritten, exit: &Exit) -> String {
    use crate::storage::{MetadataOutcome, OpenReason, Unwritten};
    let outcome = match held {
        Unwritten::Roots(outcome) => *outcome,
        Unwritten::Guard(_) => MetadataOutcome::Unformatted,
        Unwritten::Area => return exit_code(exit),
    };
    OpenReason::Metadata(outcome).to_string()
}

fn exit_reason(exit: &Exit) -> Option<String> {
    match exit {
        Exit::Fault(text) => Some(text.clone()),
        _ => None,
    }
}

fn time_refused(refused: &time_namespace::Refused, exit: &Exit) -> Ending {
    let why = exit_reason(exit).unwrap_or_else(|| format!("Exit::{exit:?}"));
    Ending::named(&refused.to_string())(why)
}

pub(super) fn records(
    (shard, holder, namespace): (Shard, &Holder, Namespace),
    sized: &Sized,
) -> (ShardRecord, VolumeRecord) {
    let record = ShardRecord {
        shard,
        generation: ShardGeneration::new(1).expect("generation 1"),
        active: holder.volume,
        owner: holder.host,
        attempts: 0,
        spare: None,
        checkpoint: None,
        cut: 0,
        pages: sized.pages,
        page_cap: sized.page_cap,
        namespace,
        ancestry: Ancestry::default(),
        standby: None,
        reach: Reach::Shared,
        label: None,
        binding: None,
    };
    let volume = VolumeRecord {
        volume: holder.volume,
        state: VolumeState::Fresh,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout: sized.layout,
        next: 1,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: vec![AttachmentEvent {
            seq: 0,
            kind: EventKind::Attach,
            host: holder.host,
            era: ERA,
            instance: None,
        }],
        shard: Some(shard),
    };
    (record, volume)
}

fn seed<S: Store, L: WatermarkLog>(
    client: Client<S, L>,
    record: ShardRecord,
    layout: Layout,
    holder: &Holder,
) -> Result<Vec<String>, Ending> {
    let shard = record.shard.get();
    let pages = (0..record.pages.get()).map(|page| format!("page-{shard}-{page}"));
    let seeded = (pages.chain([format!("shard-{shard}")]))
        .chain([format!("volume-{}", record.active.as_str())])
        .collect();
    let named = (record.reach != Reach::Shared).then_some(holder.instance);
    match Reconciler::new(client).create_first(record, layout, ERA, named) {
        Ok(_) => Ok(seeded),
        Err(ReconcileError::Store(error)) => Err(Ending::clean(store_code(&error))),
        Err(error) => Err(Ending::clean(format!(
            "ReconcileError::{}",
            variant(&error)
        ))),
    }
}

/// Binds the volume record's first attach to the holder's instance; the seed of a disk that one host reaches
/// has named it already. `expected` is the volume record the caller
/// holds the write to: the one the seed wrote, as [`records`] states it, for the seeding start, and the one the
/// survey read and [`unbound`] judged for a later start. The read that the write is conditioned on is held to
/// its shard and its events: a record that names another shard or holds other events was replaced behind the
/// seed or behind the survey, and the event that stands first in it may be another host's attach. The tenure
/// then ends refused `store` with no write, as it does for a record that holds no event.
fn bind<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    holder: &Holder,
    expected: &VolumeRecord,
) -> Result<(), Ending> {
    let refused = |error: StoreError| Ending::clean(store_code(&error));
    let read = client.read::<VolumeRecord>(Key::Volume(holder.volume));
    let read = read.map_err(refused)?;
    let held = read.value();
    let mut record = held.clone();
    let attach = match record.events.first_mut() {
        Some(attach) if held.shard == expected.shard && held.events == expected.events => attach,
        _ => {
            let why = format!(
                "the volume record names the shard {:?} with the events {:?}, and this tenure expected the shard \
                 {:?} with the events {:?}",
                held.shard, held.events, expected.shard, expected.events
            );
            return Err(Ending::named("store")(why));
        }
    };
    attach.instance = Some(holder.instance);
    client.replace(&read, record).map(drop).map_err(refused)
}

/// `unbound` recognizes the records of a seeding start that ended between its seed and its bind.
fn unbound(role: &Role, (record, volume): (&ShardRecord, &VolumeRecord), holder: &Holder) -> bool {
    let seeded = matches!(role, Role::Fresh) && record.generation.get() == 1;
    let first = volume.events.first();
    seeded
        && first.is_some_and(|attach| {
            let own = attach.kind == EventKind::Attach && attach.host == holder.host;
            own && attach.instance.is_none()
        })
}

pub(crate) fn tenure<'a, R, W>(rig: &mut R, inside: &mut W, gated: Gated<'_>) -> Tenured
where
    R: CellRig<'a>,
    W: Inside<'a, R>,
{
    let (run, cycle) = rig.scope();
    let scope = Scope {
        dir: gated.local.lock.directory().anchored(),
        run: run.to_owned(),
        cycle,
        ordinal: gated.ordinal,
        pattern: (gated.seed, gated.keys),
        publish: gated.publish,
        launch: gated.launch.clone(),
        clock: gated.clock.provider,
        kept: AtomicBool::new(false),
        taken: AtomicBool::new(false),
        unsettled: AtomicBool::new(false),
        foreign: AtomicBool::new(false),
        spared: AtomicBool::new(false),
        offered: OnceLock::new(),
        read: OnceLock::new(),
        restart_played: AtomicBool::new(false),
        queue: Mutex::new(Value::Null),
        ceiling_ns: gated.ceiling_ns,
        recovered: OnceLock::new(),
    };
    let taking = gated.successor;
    let (instance, pair) = (gated.local.binding.instance.clone(), gated.pair);
    let single = inside.single(rig, &gated.local);
    let opened = match single {
        Err(why) => Err(Ending::named("binding")(why)),
        Ok(None) => opened::<_, _, Networked>(rig, inside, gated, &scope, None),
        Ok(single) => opened::<_, _, Alone>(rig, inside, gated, &scope, single),
    };
    let mut tenured = match opened {
        Ok(mut tenured) => {
            if let Some((accepted, _)) = scope.offered.get() {
                let (record, note) = scope.stands(accepted);
                tenured.record = record;
                tenured.ended = joined(tenured.ended, note);
            }
            tenured
        }
        Err(ending) => {
            let line = taking.map(|taking| {
                taking.line(&Stated {
                    run: &scope.run,
                    cycle: scope.cycle,
                    ordinal: scope.ordinal,
                    instance: &instance,
                    pair,
                    open: Opened::Refused.word(),
                    code: &ending.code,
                    session: None,
                })
            });
            let lodged = scope.succeeded(line.as_deref()).err();
            let (record, written) = scope.refused(&ending.code, ending.fallback);
            Tenured {
                open: Opened::Refused,
                code: ending.code,
                reason: ending.reason,
                ended: joined(joined(ending.record, lodged), written),
                stopped: ending.stopped,
                installed: 0,
                record,
                start_unsettled: false,
            }
        }
    };
    tenured.start_unsettled = scope.unsettled.load(Ordering::Acquire);
    if inside.unproven(rig) {
        tenured.stopped = match tenured.stopped {
            Stopped::Clean => Stopped::Unproven("rig-unstopped".to_owned()),
            Stopped::Unfinished(what) | Stopped::Unproven(what) => Stopped::Unproven(what),
        };
    }
    tenured
}

/// No tenure calls this: [`incarnate`] holds the rule that a turn's exit is the duties' ahead of the caller's.
/// One standing case names it and asserts the same precedence.
pub(super) fn turned(exit: Option<Exit>, why: String) -> Exit {
    exit.unwrap_or(Exit::Fault(why))
}

pub(super) fn refusal(
    written: Option<Result<(), String>>,
    exit: &Exit,
) -> (String, Option<String>) {
    match written {
        Some(Err(why)) => {
            let beside = match exit {
                Exit::Stopped => None,
                Exit::Fault(text) if *text == why => None,
                exit => Some(format!("{exit:?}")),
            };
            ("Exit::Fault".to_owned(), joined(Some(why), beside))
        }
        _ => (exit_code(exit), exit_reason(exit)),
    }
}

fn joined(first: Option<String>, then: Option<String>) -> Option<String> {
    match (first, then) {
        (Some(first), Some(then)) => Some(format!("{first}; {then}")),
        (first, then) => first.or(then),
    }
}

/// An accepted open as the tenure's writer records it: warm or cold, whether a first acquisition opened it, and the
/// generation and session it serves at.
type Accepted = (Opened, bool, (u64, u64));

/// What the serving turn that read the tenure's first Publish hands the writer: its reading of the turn clock, the
/// accepted open, the successor's line, the clock's members and the checkpoint that the warm load was given.
type Submitted = (u64, Accepted, Option<String>, clock::Stated, Option<Named>);

/// What a start's record states of its tenure's first Publish: a cause word and the turn that read it committed.
/// The word classes the start by `named`, whether its store named a checkpoint as the start began, and observes
/// no trigger. `cold-open` stands for a start whose store named none: its tenure opens cold, and the duties set
/// its first publication due at that open, whatever the capture policy's time ceiling (`Duties::settle`).
/// `time-ceiling` stands for a start that loaded a named checkpoint, whose open sets none due by that rule.
fn first_publish(named: bool, turn_us: Option<u64>) -> Value {
    let cause = match named {
        true => "time-ceiling",
        false => "cold-open",
    };
    json!({"cause": cause, "turn_us": turn_us})
}

/// Whether `named`, the checkpoint a read of the shard record names, is the committed first Publish of the tenure
/// that serves at `session`. The serving turn that hands the open to its writer and the read at the tenure's end
/// both ask here, so a start's record states a first Publish by one rule.
///
/// The session says whose the checkpoint is: a tenure's session is its own acknowledged bump of the attempt
/// counter, and the record takes a new checkpoint only from a Publish, whose stage states its tenure's session.
/// The unit count says that a Publish stands behind it: a Publish names the units of its stage, and a stage holds
/// its unit 0 whatever its rows, so a checkpoint of the session that names no unit is one that no Publish of the
/// tenure submitted.
///
/// A checkpoint of the session that names a unit reads as the tenure's own, whoever wrote the record: the rule
/// refuses no such checkpoint that the tenure did not submit. One takes a write to the store's files, which lie
/// in the state directory beside the records this answer goes to. The serving turn asks only while the duties'
/// open stands `Opened`. While the duties hold their read of the record, a view of a newer record stops that
/// open where it names a checkpoint that is neither the one their read names nor one that an unsettled Publish
/// of theirs submitted. A tenure that holds no read, which a store error at a write or a reservation that the
/// chain refused leaves, is judged by less: with no Publish unsettled, a tenure over a warm layout takes the
/// next record it views as its base, whatever checkpoint that record names, and stays `Opened`, and only a
/// tenure whose attach loaded no checkpoint stops there, unless the record names none or one that its own
/// Publish wrote. Over a warm layout the duties therefore refuse nothing ahead of this rule for a checkpoint
/// that was written while they held no read.
fn first_publish_committed(named: Option<NamedCheckpoint>, session: u64) -> bool {
    named.is_some_and(|named| named.session == session && named.units != 0)
}

/// The reason code of an accepted open: warm, or cold behind a restart, or fresh behind a first acquisition.
fn open_code(open: Opened, fresh: bool) -> String {
    let reason = match (open, fresh) {
        (Opened::Warm, _) => OpenReason::OpenedWarm,
        (_, true) => OpenReason::OpenedFresh,
        (_, false) => OpenReason::OpenedCold,
    };
    reason.to_string()
}

/// The ending of an incarnation whose open was refused. A connect the tenure barred, and records its vetting step
/// refused, name the ending themselves. A
/// bring-up that ended short of `Live` with no fault is coded by its open reason, and every other end by its exit,
/// with the class of the sequence's refusal as its reason where the exit carries no text. `taken` is what the
/// tenure took from its link's cell behind a completed hand-over: a status counts as published, and goes to
/// [`HANDED`], only where that take returned one.
fn refused(
    (exit, cause, refusal): (&Exit, Cause, Option<RecoveryRefusal>),
    (barred, released): (Option<Ending>, Result<(), Cut>),
    (fallen, unpublished, taken): (Option<Fell>, Option<Box<Status>>, Option<Option<Status>>),
) -> Ending {
    if let Some(barred) = barred {
        let stopped = match (released, barred.stopped) {
            (Ok(()), stopped) => stopped,
            (released, _) => stopped(released),
        };
        return Ending { stopped, ..barred };
    }
    let (code, reason) = match cause {
        Cause::Open(reason) if fallen.is_some() && !matches!(exit, Exit::Fault(_)) => {
            let why = exit_reason(exit).or_else(|| Some(exit_code(exit)));
            (reason.to_string(), why)
        }
        Cause::TimeNamespace(namespace) => {
            let Ending { code, reason, .. } = time_refused(&namespace, exit);
            (code, reason)
        }
        _ => {
            let why = exit_reason(exit).or_else(|| refusal.map(|refusal| format!("{refusal:?}")));
            let code = match (exit, &cause) {
                (Exit::Retire(_), Cause::Fresh(check)) => retire_code(check),
                (Exit::Retire(_), Cause::Restart(check)) => retire_code(check),
                (Exit::Retire(_), Cause::Takeover(check)) => retire_code(check),
                (
                    _,
                    Cause::Fresh(crate::failover::fresh::Check::Activation(
                        crate::storage::activation::Fault::Held(held),
                    )),
                ) => looked_code(held, exit),
                _ => exit_code(exit),
            };
            (code, why)
        }
    };
    let fallback = match &fallen {
        None | Some(Fell::Back(Fallback::Kept)) => None,
        Some(Fell::Back(Fallback::Dropped(_))) => Some("dropped"),
        Some(Fell::Back(Fallback::Held(_))) => Some("held"),
        Some(Fell::Back(Fallback::Refused(StoreError::Log))) => Some("dropped-log-error"),
        Some(Fell::Back(Fallback::Refused(
            StoreError::Unknown | StoreError::Throttled | StoreError::Regression(_),
        )))
        | Some(Fell::Unwound) => Some("unknown"),
        Some(Fell::Back(Fallback::Refused(
            StoreError::Unavailable
            | StoreError::Refused(_)
            | StoreError::Absent
            | StoreError::Codec(_)
            | StoreError::Successor(_)
            | StoreError::Flip(_)
            | StoreError::Stale(_)
            | StoreError::AttemptsExhausted
            | StoreError::Withdrawn
            | StoreError::Namespace,
        ))) => Some("refused"),
    };
    if let Some(Some(status)) = taken {
        HANDED.set(Some(status));
    }
    let unpublished = unpublished.is_some() || taken == Some(None);
    Ending {
        reason,
        record: unpublished.then(|| "final status unpublished".to_owned()),
        fallback,
        ..Ending::behind(code, released)
    }
}

struct Prepared<S, L> {
    client: Client<S, L>,
    holder: Holder,
    shard: Shard,
    inputs: Inputs,
    role: Role,
    named: bool,
    seeded: Vec<String>,
    storage: Result<Storage<TestPlatform>, Ending>,
    /// The shard record and the volume's layout the owner-only sizing checks read. For a role that owns, the
    /// storage is built and pool-checked for that layout.
    sized_on: (ShardRecord, Layout),
}

fn pooled(
    arena: &BufferArena<TestPlatform>,
    storage: &Storage<TestPlatform>,
) -> Result<(), Ending> {
    let (pools, chunk) = (arena.config(), storage.record.chunk_len());
    let receive = pools.pool(PoolKind::ReceiveWrite);
    if !receive.buffer_len.is_multiple_of(chunk) {
        let why = format!(
            "the arena's receive-write buffers of {} bytes hold no whole record chunks of {chunk}",
            receive.buffer_len
        );
        return Err(Ending::named("bounds")(why));
    }
    let response = pools.pool(PoolKind::ReadResponse).buffer_len;
    let header = storage.pool.image.largest.header_bytes(0);
    let read = crate::storage::volume::ReadSpan::new(chunk, response, u32::MAX, header);
    if !read.holds_header() {
        let why = format!(
            "the arena's read-response buffers of {response} bytes fall below the {} a record's \
             header and first chunk take",
            read.needed()
        );
        return Err(Ending::named("bounds")(why));
    }
    let retired = arena.report(PoolKind::ReceiveWrite).retired;
    let buffers = receive.count.saturating_sub(retired);
    fills_held(buffers, storage).map_err(Ending::named("bounds"))
}

/// `fills_held` is the gated owner's one comparison of a tenure's receive-write buffers with its storage's fills,
/// the bound the volume's attach holds behind it. [`pooled`] hands it the buffers of the arena as placed, less the
/// retired ones, and the commands' preflight ([`super::commands::carried`]) those of the pool plan that the tenure
/// places, less the ones that a takeover's disk borrows. Where the placed arena holds every buffer of its plan, a width the tenure's check refuses is refused
/// ahead of the launch with the same figures; where it has retired a buffer, the tenure's check alone refuses a
/// width that the plan still holds.
///
/// # Errors
///
/// The sentence with both figures, where `buffers` fall below the storage's fill records and one.
pub(super) fn fills_held(buffers: u32, storage: &Storage<TestPlatform>) -> Result<(), String> {
    let needed = storage.fill_records.saturating_add(1);
    if (buffers as usize) < needed {
        return Err(format!(
            "the arena's {buffers} receive-write buffers fall below the {needed} the storage's fills need"
        ));
    }
    Ok(())
}

fn prepared(
    gated: &Gated<'_>,
    scope: &Scope<'_>,
    (sized, reach): (&Sized, Reach),
    (bounds, limits, arena): (Bounds, ReservationLimits, &BufferArena<TestPlatform>),
) -> Result<Prepared<impl Store + Send + use<>, impl WatermarkLog + Send + use<>>, Ending> {
    let lock = gated.local.lock;
    // Marker reads and leftover removal use `scope.dir`, which names the directory the lock holds under the two
    // conditions `Scope::dir` states, whatever its state path names.
    match super::super::cell::owner::condemned_at_draw(&scope.dir) {
        Ok(false) => {}
        Ok(true) => return Err(Ending::named("store")(MARKED.to_owned())),
        Err(cut) => return Err(Ending::named("store")(cut.what)),
    }
    if let Some(taking) = gated.successor {
        let start = (scope.run.as_str(), scope.cycle, scope.ordinal);
        let admitted = taking.admitted(lock, &gated.local.binding, (&scope.dir, start));
        admitted.map_err(Ending::named(super::successor::CARRIED))?;
    }
    let (mut client, (shard, host, namespace)) =
        crate::soak::gated_client(lock).map_err(Ending::named("store"))?;
    let host = gated.successor.map_or(host, |_| super::successor::host());
    let binding = &gated.local.binding;
    let volume = VolumeId::new(&binding.volume).ok_or_else(|| Ending::clean("binding"))?;
    let instance = InstanceId::new(&binding.instance).ok_or_else(|| Ending::clean("binding"))?;
    let holder = Holder {
        volume,
        host,
        instance,
    };
    let inputs = Inputs::new(shard, holder, bounds, limits, INTERVALS)
        .ok_or_else(|| Ending::named("bounds")("the limits disagree with the bounds".to_owned()))?;
    let started = |seeded: &[String], named: bool| {
        (scope.start(named, seeded, None)).map_err(Ending::named("record"))
    };
    let carried = |layout| {
        sizing::storage(gated.shape, gated.pattern, layout)
            .map(|storage| gated.clock.provider.contracted(storage))
            .map_err(Ending::named("sizing-storage"))
    };
    let (named, seeded, built) = match client.read::<ShardRecord>(Key::Shard(shard)) {
        Ok(read) => {
            let named = read.value().checkpoint.is_some();
            started(&[], named)?;
            (named, Vec::new(), None)
        }
        Err(StoreError::Absent) => {
            match client.read::<VolumeRecord>(Key::Volume(holder.volume)) {
                Err(StoreError::Absent) => {}
                Ok(_) => {
                    let why = "the bound volume's record stands with no shard record".to_owned();
                    return Err(Ending::named("store")(why));
                }
                Err(error) => return Err(Ending::clean(store_code(&error))),
            }
            started(&[], false)?;
            let storage = carried(&sized.layout)?;
            pooled(arena, &storage)?;
            let (record, provisioned) = records((shard, &holder, namespace), sized);
            let seeded = seed(
                client,
                ShardRecord { reach, ..record },
                sized.layout,
                &holder,
            )?;
            started(&seeded, false)?;
            client = (crate::soak::gated_client(lock).map_err(Ending::named("store"))?).0;
            if reach == Reach::Shared {
                bind(&mut client, &holder, &provisioned)?;
            }
            (false, seeded, Some(storage))
        }
        Err(error) => return Err(Ending::clean(store_code(&error))),
    };
    let (role, recorded, record) = crate::host::survey(&mut client, shard, &holder)
        .map_err(|error| Ending::clean(store_code(&error)))?;
    scope.noted(&record);
    let ours = matches!(role, Role::Fresh | Role::Restart);
    let ours = ours || gated.successor.is_some();
    if ours && record.reach != reach {
        let check = SingleReachCheck::Reach(record.reach);
        let refused = Exit::Refused(Refusal::SingleReach(check));
        return Err(Ending::clean(exit_code(&refused)));
    }
    if ours {
        sizing::carried(&recorded.layout, &sized.layout)
            .map_err(Ending::named("sizing-carried"))?;
        // The seeded arm built its storage and checked its pool for the sized layout ahead of the survey's read.
        // A record that reads another layout there was replaced behind the seed's write; the check above passes
        // one that differs by a larger prefix alone, for the arm that builds its storage from the record. This
        // tenure's storage carries the sized layout alone, so the tenure ends under the layout check's code,
        // ahead of every write of its sequence.
        if built.is_some() && recorded.layout != sized.layout {
            let why = format!(
                "pattern: the volume record's layout {:?} differs from the layout {:?} that this tenure seeded \
                 and built its storage for",
                recorded.layout, sized.layout
            );
            return Err(Ending::named("sizing-carried")(why));
        }
    }
    if ours && record.page_cap.get() as usize > ITEM_LIMIT {
        let why = format!(
            "pattern: the shard record's page cap of {} bytes passes the store's item limit of {ITEM_LIMIT}",
            record.page_cap
        );
        return Err(Ending::named("sizing-pages")(why));
    }
    if ours && (record.pages != sized.pages || record.page_cap < sized.page_cap) {
        let why = format!(
            "pattern: the shard record's {} pages of {} bytes carry no tenure that needs {} of {}",
            record.pages, record.page_cap, sized.pages, sized.page_cap
        );
        return Err(Ending::named("sizing-pages")(why));
    }
    if ours {
        pages_hold(&mut client, &record)?;
    }
    let storage = match (built, ours) {
        (Some(storage), _) => Ok(storage),
        (None, true) => {
            let storage = carried(&recorded.layout)?;
            pooled(arena, &storage)?;
            Ok(storage)
        }
        (None, false) => carried(&sized.layout),
    };
    if gated.successor.is_none()
        && unbound(&role, (&record, &recorded), &holder)
        && scope.started_earlier()
    {
        bind(&mut client, &holder, &recorded)?;
    }
    Ok(Prepared {
        client,
        holder,
        shard,
        inputs,
        role,
        named,
        seeded,
        storage,
        sized_on: (record, recorded.layout),
    })
}

/// Whether the records the incarnation's role read returned stand as the owner-only sizing checks of `prepared`
/// read them: the shard record's reach, page count and page cap, the volume record's layout, and coverage pages
/// inside their cap. The pages are read through `client`, the client the incarnation's sequence goes on through.
fn sized_still<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    (volume, record): (&VolumeRecord, &ShardRecord),
    (sized, layout): &(ShardRecord, Layout),
) -> Result<(), Ending> {
    let read = (record.reach, record.pages, record.page_cap);
    if read != (sized.reach, sized.pages, sized.page_cap) || volume.layout != *layout {
        let why = "the records the sizing read stand otherwise".to_owned();
        return Err(Ending::named("sizing")(why));
    }
    pages_hold(client, record)
}

fn pages_hold<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    record: &ShardRecord,
) -> Result<(), Ending> {
    let cap = record.page_cap.get() as usize;
    for page in 0..record.pages.get() {
        let read = (client.read::<CoveragePage>(Key::Page(record.shard, page)))
            .map_err(|error| Ending::clean(store_code(&error)))?;
        let held = read.value();
        if held.saturated || held.encoded_len() > cap {
            let why = format!(
                "pattern: coverage page {page} holds {} bytes of a {cap}-byte cap, saturated {}",
                held.encoded_len(),
                held.saturated
            );
            return Err(Ending::named("sizing-pages")(why));
        }
    }
    Ok(())
}

struct Checked<'a> {
    limits: ReservationLimits,
    planner: Planner,
    arena: &'a BufferArena<TestPlatform>,
}

fn kept<'a, R: CellRig<'a>, T>(rig: &RefCell<&mut R>, held: T, what: &str) -> Result<(), Cut> {
    rig.borrow_mut().contain(held);
    Err(Cut::unproven(what))
}

fn preflight<'a, R, W>(rig: &R, inside: &W, gated: &Gated<'_>) -> Result<Checked<'a>, Ending>
where
    R: CellRig<'a>,
    W: Inside<'a, R>,
{
    if inside.unproven(rig) {
        return Err(Ending {
            stopped: Stopped::Unproven("rig-unstopped".to_owned()),
            ..Ending::clean("rig-unstopped")
        });
    }
    inside
        .binds(rig, &gated.local)
        .map_err(Ending::named("binding"))?;
    let held = LocalSource::local(&gated.local)
        .map_err(|error| Ending::named("local")(format!("{error:?}")))?;
    if held.pair() != gated.pair || inside.issued(rig, gated.pair) != gated.pair {
        return Err(Ending::clean("pair"));
    }
    if gated.shape.bytes > rig.cap() {
        let why = format!(
            "bytes: the shape's {} bytes pass the rig's cap of {}",
            gated.shape.bytes,
            rig.cap()
        );
        return Err(Ending::named("sizing-pattern")(why));
    }
    let limits = inside.limits();
    let (report, preempt) = (limits.report_timeout(), limits.preempt_timeout());
    if report.min(preempt) < DEADLINE_FLOOR_US {
        let why = format!(
            "the limits' timeouts of {report} and {preempt} us fall below {DEADLINE_FLOOR_US} us"
        );
        return Err(Ending::named("bounds")(why));
    }
    if preempt > WINDOW_US {
        let why = format!(
            "the limits' preempt timeout of {preempt} us passes the window of {WINDOW_US} us"
        );
        return Err(Ending::named("bounds")(why));
    }
    let (planner, arena) = (rig.planner(), rig.arena());
    carried((&planner, arena), limits, gated.shape).map_err(Ending::named("bounds"))?;
    Ok(Checked {
        limits,
        planner,
        arena,
    })
}

fn carried(
    (planner, arena): (&Planner, &BufferArena<TestPlatform>),
    limits: ReservationLimits,
    shape: &Shape,
) -> Result<(), String> {
    let depth = u32::from(planner.table_depth);
    let burst = planner.tick.submit_burst.max(planner.tick.terminal_burst);
    if burst > depth {
        return Err(format!(
            "the tick's burst of {burst} commands passes the rig's table depth of {depth}"
        ));
    }
    let values = shape.values();
    let commands = limits.commands();
    let shares =
        u64::from(values.read_commands) + u64::from(values.metadata_commands) + u64::from(commands);
    if shares >= u64::from(depth) {
        return Err(format!(
            "the read, metadata and reservation commands, {shares} in all, leave no slot of the rig's table \
             depth of {depth}"
        ));
    }
    let pools = arena.config();
    if let Some(kind) = (PoolKind::STORAGE.into_iter()).find(|kind| pools.pool(*kind).count == 0) {
        return Err(format!("the arena holds no {kind:?} pool"));
    }
    let maintenance = arena.report(PoolKind::Maintenance).free;
    if values.metadata_commands > maintenance {
        let needed = values.metadata_commands;
        return Err(format!(
            "the shape's {needed} metadata commands pass the arena's {maintenance} free maintenance buffers"
        ));
    }
    let pool = arena.report(PoolKind::Reservation);
    if commands > pool.free {
        let free = pool.free;
        return Err(format!(
            "the limits' {commands} reservation commands pass the arena's {free} free reservation buffers"
        ));
    }
    let (bytes, held) = (limits.report_bytes(), pool.buffer_len);
    if bytes > held {
        let registrants = limits.registrants();
        return Err(format!(
            "a Report of {registrants} registrants takes {bytes} bytes, above the arena's reservation \
             buffers of {held} bytes"
        ));
    }
    Ok(())
}

/// The control buffers the owner's receive pool keeps from data use.
const RECEIVE_RESERVE: u32 = 8;

/// The owner's endpoint for a tenure of `shape` over `arena`. Its one principal runs the whole PUT cap, [`sizing::put_cap`]. The request table holds that cap beside the read-backed slots, the lesser of the shape's read operations and the arena's response buffers over one read's, which is the count the owner's start hands its serve core. Both GET reserves are those slots, and the session and serve slots are the table's.
pub(super) fn endpoint(shape: &Wide<'_>, arena: &BufferArena<TestPlatform>) -> OwnerConfig {
    let values = shape.values();
    let response = arena.config().pool(PoolKind::ReadResponse).count;
    let held = crate::net::buffers_a_read(values.read_ahead, u32::MAX);
    let backed = crate::net::read_backed(values.read_ops, response, held);
    let puts = sizing::put_cap(shape);
    let slots = puts.saturating_add(backed);
    let share = |count: u32| count / super::cut::peers();
    let mut config = crate::net::owner_tests::OWNER;
    (config.request_slots, config.peer_requests) = (slots, share(slots));
    (config.get_reserve, config.peer_get_reserve) = (backed, share(backed));
    (config.caps.slots, config.serve.slots) = (share(slots), slots);
    config.serve.replies = config.serve.replies.max(slots);
    (
        config.put.puts,
        config.put.peer_puts,
        config.put.run_waiters,
    ) = (puts, share(puts), puts);
    config
}

/// The buffers of the owner's receive pool under `config`: [`RECEIVE_RESERVE`] control buffers and a data buffer for each fragment of each PUT's window, 24 at the least.
pub(super) fn receive_buffers(config: &OwnerConfig) -> u32 {
    let windows = config.put.puts.saturating_mul(config.put.window);
    windows.max(24).saturating_add(RECEIVE_RESERVE)
}

fn opened<'a, R, W, K>(
    rig: &mut R,
    inside: &mut W,
    gated: Gated<'_>,
    scope: &Scope<'_>,
    single: Option<Single<'_>>,
) -> Result<Tenured, Ending>
where
    R: CellRig<'a>,
    W: Inside<'a, R>,
    K: Reaching,
{
    if let Err(refused) = time_namespace::check(gated.time) {
        return Err(time_refused(&refused, &Exit::Rerun(Rerun::TimeNamespace)));
    }
    let gate = HostGate::qualified();
    let Checked {
        limits,
        planner,
        arena,
    } = preflight(rig, inside, &gated)?;
    let bounded = |error: &dyn std::fmt::Debug| Ending::named("bounds")(format!("{error:?}"));
    let bounds = Bounds::new(
        limits.registrants(),
        1,
        WINDOW_US,
        limits.report_timeout(),
        REPORT_PERIOD_US,
        0,
    )
    .map_err(|error| bounded(&error))?;
    let periods = Periods::new(
        &bounds,
        VIEW_US,
        LISTING_US,
        (STORE_DEADLINE_US, LISTING_DEADLINE_US),
    )
    .map_err(|error| bounded(&error))?;
    let sized = sizing::sized(gated.shape, gated.pattern, &gated.shape.bounds())
        .map_err(Ending::named("sizing-pattern"))?;
    if crate::storage::contain(gated.ticks_ns)
        .unwrap_or(None)
        .is_none()
    {
        gated.stop.store(true, Ordering::Release);
        return Err(Ending::clean("clock"));
    }
    let reach = single.as_ref().map_or(Reach::Shared, |single| {
        crate::bind::identity_reach(single.mapped.kind, single.mapped.pci)
    });
    let provider = (gated.clock.open)().map_err(Ending::named("clock-provider"))?;
    let Prepared {
        client,
        holder,
        shard,
        inputs,
        role,
        named,
        seeded,
        storage,
        sized_on,
    } = prepared(&gated, scope, (&sized, reach), (bounds, limits, arena))?;
    // The pool is built behind the sizing: for a role that owns, its checks held the PUT cap to the arena's receive-write buffers, so the pool's bytes follow a cap the rig carries.
    let config = endpoint(gated.shape, arena);
    let packets = crate::net::owner_tests::packet_arena(receive_buffers(&config), 16_384);
    let receive = PacketPool::new(&packets, PoolKind::PacketReceive, RECEIVE_RESERVE)
        .map_err(|error| Ending::named("packets")(format!("{error:?}")))?;
    inside.laid(&sized_on.1);
    super::cut::laid(sized_on.1.units.saturating_mul(IO_UNIT as u64));
    PREPARED.with(|hook| {
        if let Some(hook) = hook.borrow_mut().as_mut() {
            hook();
        }
    });
    let rig = RefCell::new(rig);
    let inside = RefCell::new(inside);
    let unplanned = TestPlatform::heap(4096);
    let platform = storage
        .as_ref()
        .map_or(&unplanned, |storage| &storage.platform);
    let turns = Turns::new(
        &rig,
        platform,
        gated.ticks_ns,
        gated.patience_us,
        gated.stop,
    );
    let clocked = |ending: Ending| match turns.failed() {
        true => Ending {
            reason: joined(Some(ending.code), ending.reason),
            code: "clock".to_owned(),
            ..ending
        },
        false => ending,
    };
    let entries = crate::net::owner_tests::entries();
    let memory = Memory::new().map_err(Ending::named("wire"))?;
    let pool = memory.pool().map_err(Ending::named("wire"))?;
    let (near, owner_end, net) = crate::net::link::network(64, 8400, 21, [Faults::default(); 2]);
    let carried = super::cut::carried(owner_end).map_err(Ending::named("wire"))?;
    let principals = &crate::net::owner_tests::PRINCIPALS[..super::cut::peers() as usize];
    let barred: RefCell<Option<Ending>> = RefCell::new(None);
    let (pair, lock) = (gated.pair, gated.local.lock);
    // `prepared` runs its owner-only sizing checks for the role it reads, on the records it reads. The
    // incarnation reads the role and the records again and hands them to the vetting step below, with the store
    // client its sequence goes on through, ahead of every write of the sequence and of its connect. The step
    // refuses where the first read sized no owner (code `role`), and where the records the sizing read stand
    // otherwise at the incarnation's read (code `sizing`, the page check's own, or the store's code for a
    // coverage page it could not read): a record that changed under an unchanged owner role serves no tenure on
    // checks of another record. The step reads through the incarnation's one client, so the check opens no store
    // and the tenure's watermark has one writer. A record that changes behind the incarnation's read is the
    // sequence's own checks'.
    let sized_as_owner = matches!(role, Role::Fresh | Role::Restart);
    let restarting = Cell::new(None::<Reach>);
    let replayed = Rc::<Replayed>::default();
    let vet =
        |client: &mut Client<_, _>, read: Role, volume: &VolumeRecord, record: &ShardRecord| {
            VETTING.with(|hook| {
                if let Some(hook) = hook.borrow_mut().as_mut() {
                    hook();
                }
            });
            restarting.set(matches!(read, Role::Restart).then_some(record.reach));
            if matches!(read, Role::Restart) {
                replayed.begun(&volume.layout);
            }
            let outdated = match (read, sized_as_owner) {
                // `vet` requires owner sizing only for `Fresh` and `Restart` reads.
                (Role::Standby { .. } | Role::Unnamed, _) => None,
                (_, false) => {
                    let why = "the role read ahead of the sizing named no owner".to_owned();
                    Some(Ending::named("role")(why))
                }
                (_, true) => sized_still(client, (volume, record), &sized_on).err(),
            };
            match outdated {
                Some(barring) => {
                    let code = barring.code.clone();
                    *barred.borrow_mut() = Some(barring);
                    Err(code)
                }
                None => Ok(()),
            }
        };
    let tap = gated.successor.map(Taking::tap);
    let connect = |kept: Option<Kept>| {
        let issued = inside.borrow().issued(&**rig.borrow(), pair);
        let held = LocalSource::local(lock);
        let barring = match held.as_ref().map(|record| record.pair()) {
            Err(error) => Some(Ending::named("local")(format!("{error:?}"))),
            Ok(held) if held != pair || issued != pair => Some(Ending::clean("pair")),
            Ok(_) => None,
        };
        if let Some(barring) = barring {
            *barred.borrow_mut() = Some(barring);
            let refused = SpdkAttachError::Authority(AdmissionError::Key);
            return Err(ConnectError::Attach(refused));
        }
        let restart = held.ok().zip(restarting.get());
        let started = match (kept, restart, storage.as_ref()) {
            (Some(Kept::Admission(admitted)), _, Ok(storage)) => {
                let (mut inside, mut rig) = (inside.borrow_mut(), rig.borrow_mut());
                inside.fresh(&mut **rig, &gated.local, (admitted, reach), storage)
            }
            (Some(Kept::Built(entry)), Some((record, reach)), Ok(storage)) => {
                let held = (record, reach, &entry);
                let (mut inside, mut rig) = (inside.borrow_mut(), rig.borrow_mut());
                let started = inside.restart(&mut **rig, &gated.local, held, storage);
                started.inspect(|(_, attach)| {
                    let played = matches!(attach, Attacher::Rig);
                    scope.restart_played.store(played, Ordering::Release);
                })
            }
            _ => {
                let started = inside.borrow_mut().gated(&mut **rig.borrow_mut());
                started.map(|disk| (disk, Attacher::Rig))
            }
        };
        match started {
            Ok((capped, attacher)) => {
                let (stated, _) = queued(json!({}), granted(capped.attach_facts()));
                *scope.queue.lock().unwrap_or_else(PoisonError::into_inner) =
                    stated["queue"].clone();
                let capped = inside.borrow_mut().wrap(capped, pair);
                Ok((
                    Relayed::tapped(capped, tap, Rc::clone(&replayed)),
                    pair,
                    attacher,
                ))
            }
            Err(refused) => {
                let stop = match (refused.unproven, refused.stop) {
                    (true, what) => {
                        Err(Cut::unproven(what.unwrap_or_else(|| refused.code.clone())))
                    }
                    (false, Some(what)) => Err(Cut::new(what)),
                    (false, None) => Ok(()),
                };
                *barred.borrow_mut() = Some(Ending {
                    reason: refused.reason,
                    ..Ending::behind(refused.code, stop)
                });
                Err(ConnectError::Attach(SpdkAttachError::Connect))
            }
        }
    };
    let bound = || SpdkAttachError::Authority(AdmissionError::Binding);
    let locked = move || lock.mappings().ok().and_then(|mappings| mappings.nvme);
    let connect = K::connector(|kept: Option<Kept>| {
        let entry = match &kept {
            Some(Kept::Admission(admission)) => Some(admission.entry()),
            Some(Kept::Built(built)) => Some(built),
            None => None,
        };
        if entry.is_some_and(|entry| locked().as_ref() != Some(entry)) {
            *barred.borrow_mut() = Some(Ending::clean("binding"));
            return Err(ConnectError::Attach(bound()));
        }
        connect(kept)
    });
    let mut plane = crate::failover::sim::Plane {
        listed: BTreeMap::from([(holder.volume, vec![holder.instance.as_str().to_owned()])]),
        down: 0,
    };
    let mut client = client;
    if let Some(taking) = gated.successor {
        let held = (&mut client, &gated.local);
        let waited = taking.enrolled((lock, pair), &inputs, held, (arena, &turns, gated.time));
        waited.map_err(|(code, why)| clocked(Ending::named(code)(why)))?;
    }
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let Some(started) = turns.read() else {
        return Err(Ending::clean("clock"));
    };
    // The reading above dates the recovery's start. The first reading an incarnation asks for is that start, and
    // it takes this one, so no reading of the turn clock falls between the validated one and the sequence.
    // `lane` stores its clock reading in `sampled` so the incarnation builds duties at that timestamp.
    let sampled = Cell::new(Some(started));
    let stop = |disk: Relayed<W::Inner>| {
        let capped = inside.borrow_mut().unwrap(disk.into_capped());
        rig.borrow_mut().stop_driver(capped)
    };
    let storage = match &storage {
        Ok(storage) => storage,
        Err(ending) => {
            // `prepared` returns a refused sizing only beside a role that is no owner's. A retired role and an
            // unnamed one run no sequence and touch no device, so the tenure ends as an incarnation of that role
            // does. A named standby waits inside its incarnation and may take over, which needs the storage: no
            // wait ran, and the tenure ends on the refused sizing with its reason.
            let ending = match role {
                Role::Retired => Ending::clean(exit_code(&Exit::Retired)),
                Role::Unnamed => Ending::clean(WAITS),
                Role::Standby { .. } | Role::Fresh | Role::Restart => Ending {
                    reason: ending.reason.clone(),
                    ..Ending::clean(ending.code.clone())
                },
            };
            return Err(clocked(ending));
        }
    };
    let endpoint = Endpoint {
        config,
        keys: Keys {
            principals,
            entries: &entries[..principals.len()],
            epoch: 1,
            put: principals,
        },
        transport: carried,
        receive: &receive,
        body_check_cpus: Vec::new(),
    };
    let link = Rc::new(crate::host::link::Link::default());
    if let Some(taking) = gated.successor {
        taking.planted(&link, shard);
    }
    let (mut discarded, mut recovery, mut unprinted) =
        (std::io::sink(), std::io::sink(), std::io::sink());
    let mut budget = EngineBudget::new(planner.budget);
    let mut refusals = Refusals::default();
    let unbound = |_: crate::failover::records::Host| None::<InstanceId>;
    // The incarnation holds the local records for its whole run, beside the serving turns' reads of `gated`.
    let mut local = FreshRecords {
        lock: gated.local.lock,
        host: gated.local.host,
        metadata: gated.local.metadata,
        binding: gated.local.binding.clone(),
        key: gated.local.key,
    };
    // The serving loop reads `halt`: each serving turn copies `gated.stop` into it, and a refused open and
    // `release`, the caller's stop of the custody, set it, so an exit that parks ends its park before the first
    // role read.
    let halt = AtomicBool::new(false);
    let captured = CaptureConfig {
        time_ceiling_ns: gated.ceiling_ns,
        ..CAPTURE
    };
    let incarnation = Composition {
        announce: Announce {
            link: &link,
            run: crate::host::link::tests::run(std::process::id()),
            ended: None,
            unsettled: false,
            tries: std::num::NonZeroU32::MIN,
            taken_us: 0,
        },
        inputs: &inputs,
        instance: &unbound,
        execution: Execution::new([0; EXECUTION]),
        client,
        state: local.lock.state_dir(),
        local: &mut local,
        plane: &mut plane,
        refusals: &mut refusals,
        device: Device {
            connect,
            arena,
            clock: &turns,
            single,
        },
        clock: (gated.serving_clock)(),
        recovery: &mut status,
        attachment: Attachment {
            storage,
            clock: provider,
            depth: planner.table_depth,
            grant: sizing::grant(),
            tick: planner.tick,
        },
        endpoint,
        budget: &mut budget,
        serving: incarnation::Serving {
            plane: None,
            bounds: gated.shape.bounds(),
            periods,
            capture: Some((
                captured,
                EngineBudget::unlimited(),
                incarnation::PassShape {
                    run_units: 1,
                    walk_slots: crate::failover::records::UNIT_ENTRIES as u32,
                    defer_blocks: 0,
                    spread_unit_ns: 0,
                },
            )),
            roll: None,
            spaced: false,
            requests: super::handoff::requests(),
            status_us: Some(STATUS_US),
            next_start: super::handoff::next_start(),
        },
        stop: &halt,
        // A standby's wait here ends at its first view period, since the park stores `halt`: no detector window
        // and no enrollment. A boot clock that cannot be read reads behind every expiry, so no witness starts a
        // takeover.
        witness_us: &mut || boot_ticks().map_or(u64::MAX, |ticks| ticks / 1_000),
        window_us: 0,
        persist: &mut |_| Err(AdmissionError::AttemptConsumed),
        attached: &mut || false,
        record: &mut recovery,
        sink: &mut discarded,
        opens: &mut unprinted,
        patience_us: gated.patience_us,
        time: gated.time,
    };
    // The tests' hooks at the points inside the incarnation, and what the tenure reads of three of them. Like the
    // agent's caller, the gated owner takes a handed final status from its link's cell, at the hand-over: only a
    // take that returns the status counts as published, and that status goes to `HANDED` there. The serving turn
    // whose duties returned an exit sets `duty_ended` ahead of that turn's hook, and that turn ends the tenure.
    let (short, handed) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(None)));
    let (ended_short, handed_over, cell) =
        (Rc::clone(&short), Rc::clone(&handed), Rc::clone(&link));
    let duty_ended = Rc::new(Cell::new(false));
    let duty_ends = Rc::clone(&duty_ended);
    let planted = move |point| match point {
        Point::Unbrought => {
            ended_short.set(true);
            UNBROUGHT.with(|hook| {
                if let Some(hook) = hook.borrow_mut().as_mut() {
                    hook();
                }
            });
        }
        Point::Handed => {
            let taken = cell.status.take();
            if taken.is_some() {
                HANDED.set(taken);
            }
            handed_over.set(Some(taken));
        }
        Point::LaneEnds => LANE_ENDS.with(|ends| {
            if let Some(ends) = ends.borrow_mut().as_mut() {
                ends();
            }
        }),
        Point::DutyEnds => duty_ends.set(true),
    };
    // The thread's hook comes back when the tenure returns or unwinds.
    let _replanted =
        Replanted(incarnation::AT.with(|at| at.borrow_mut().replace(Box::new(planted))));
    let wires = Rc::clone(&net);
    let (live, dutied) = (Cell::new(false), Cell::new(false));
    let withdrawn = Cell::new(false);
    // A stop request withdraws a bring-up between its attach and its end. `live` is set when the incarnation
    // calls `lane`, whether or not the lane then starts. From there a reading that finds `dutied` clear kills
    // the link, so a teardown's drain ends: the accepted open's report and each serving turn's hook set
    // `dutied`, and the reading behind them clears it. The reading the lane closure left in `sampled` is handed
    // out first, as the timestamp the duties are built at.
    let now = || {
        if let Some(sampled) = sampled.take() {
            return sampled;
        }
        if live.get() {
            if !dutied.replace(false) {
                let mut net = wires.borrow_mut();
                net.kill(0);
                net.release_tx();
            }
        } else if !short.get() && storage.is_issued() {
            // The reading comes first and the stop flags behind it, so a request that the reading itself raises
            // withdraws the bring-up at that reading's turn.
            BRINGING.set(BRINGING.get() + 1);
            let read = turns.now();
            let stopping =
                gated.stop.load(Ordering::Acquire) || gated.requested.load(Ordering::Acquire);
            if stopping && !withdrawn.replace(true) {
                storage.withdraw();
            }
            return read;
        }
        turns.now()
    };
    let accepted: Cell<Option<Accepted>> = Cell::new(None);
    let refused_for: RefCell<Option<Cause>> = RefCell::new(None);
    let opened = |open: &Opening| {
        let session = |g: &ShardGeneration, a: &ActivatedEpoch| {
            (g.get(), session_of(g.get() as u32, a.get()))
        };
        dutied.set(true);
        accepted.set(match open {
            Opening::Warm(g, a, ..) => Some((Opened::Warm, false, session(g, a))),
            Opening::Cold(g, a, ..) => Some((Opened::Cold, false, session(g, a))),
            Opening::Fresh(g, a, ..) => Some((Opened::Cold, true, session(g, a))),
            Opening::Refused(cause) => {
                *refused_for.borrow_mut() = Some(cause.clone());
                halt.store(true, Ordering::Release);
                None
            }
        });
    };
    let (installed, observed) = (Cell::new(0), Cell::new(None::<u64>));
    let unstarted = Cell::new(None::<String>);
    let serving: RefCell<Option<Result<Serving<'_, '_>, String>>> = RefCell::new(None);
    let release = |held: Held<'_, '_, '_, TestPlatform, Relayed<W::Inner>, _>| {
        halt.store(true, Ordering::Release);
        // The lane's thread is joined behind this stop: by the duties' end, or by their drop where the stop unwinds.
        super::instants::lane_ends();
        // The operations' wire and server end here, with the driver's stop and ahead of the store lane's end.
        let serving = serving.borrow_mut().take();
        let serving = serving.as_ref().and_then(|serving| serving.as_ref().ok());
        // The serving has ended: a latched endings record tells its cause here, once.
        if let Some(why) = serving.and_then(|serving| serving.endings.as_ref()?.latched()) {
            told(format_args!("{why}"));
        }
        let read = serving.is_some_and(Serving::reads_the_close);
        let closed = read
            .then(|| crate::storage::contain(gated.clock_us).unwrap_or(None))
            .flatten();
        let released = match held {
            Held::Driver { disk, .. } => {
                let returned = (inside.borrow_mut()).returned(disk, refused_for.borrow().as_ref());
                match returned {
                    Ok(disk) => stop(disk),
                    Err(table) => kept(&rig, table, "returned-write"),
                }
            }
            Held::Table { table, .. } => kept(&rig, table, "fencer-table"),
            Held::Volume { kept: volume, .. } => {
                // A drain that unwound ahead of its first close has no progress to name.
                let what = match volume.1 {
                    Some(progress) => format!("close {progress:?}"),
                    None => "close unwound".to_owned(),
                };
                kept(&rig, volume, &what)
            }
            Held::Owner(owner) => kept(&rig, owner, "shutdown"),
            // A custody whose release unwound was dropped in the frame that unwound, the driver with it: no
            // stop of it is proven, whatever the transport that is left.
            Held::Unwound(_) => Err(Cut::unproven("release unwound")),
            // An end whose connect never ran and that parks hands over its transport alone. The gated transport
            // is the in-memory link, which holds no device, and no connect kept one.
            Held::Transport(_) => Ok(()),
            // The custody says that the connect ran and refused. What the gated connect kept is a driver's
            // start that it refused, whose stop the rig ran and the connect recorded: this stop answers with
            // that verdict, so a start whose stop stayed unproven or unfinished is followed by no park.
            Held::Refused(_) => match barred.borrow().as_ref().map(|barred| &barred.stopped) {
                Some(Stopped::Unproven(what)) => Err(Cut::unproven(what.clone())),
                Some(Stopped::Unfinished(what)) => Err(Cut::new(what.clone())),
                _ => Ok(()),
            },
        };
        // The tenure's result reads the rig's own record of a stop it could not prove. This stop answers from
        // it too, for every custody: a release that returned clean over such a rig is no proven stop, so no
        // park and no parked status follow it.
        let released = match released {
            Ok(()) if inside.borrow().unproven(&**rig.borrow()) => {
                Err(Cut::unproven("rig-unstopped"))
            }
            released => released,
        };
        match serving.and_then(|serving| serving.closed(closed)) {
            Some(cut) => Err(Cut::new(cut).behind(released)),
            None => released,
        }
    };
    let latest = Cell::new(None);
    let (incarnated, write) = std::thread::scope(|threads| {
        let waiting = Cell::new(gated.successor.is_some_and(Taking::waits));
        let (submit, submitted) = mpsc::channel::<Submitted>();
        let (report, reported) = mpsc::channel::<Result<(), String>>();
        let seeded_here = &seeded;
        let writer = move || {
            let Ok((turn_us, accepted, succeeded, stated, loaded)) = submitted.recv() else {
                return;
            };
            let (open, fresh, session) = accepted;
            let code = open_code(open, fresh);
            let written = crate::storage::contain(|| {
                (scope.start(named, seeded_here, Some(Some(turn_us))))
                    .and_then(|()| scope.succeeded(succeeded.as_deref()))
                    .and_then(|()| scope.loaded(open, loaded))
                    .and_then(|()| scope.accepted(open, &code, session, &stated))
            });
            let panicked = || "open record writer panicked".to_owned();
            let written = written.unwrap_or_else(|_| Err(panicked()));
            drop(report.send(written));
        };
        let write = RefCell::new(Write::Idle);
        let (state, stated) = mpsc::channel::<Status>();
        let keeper = move || {
            while let Ok(first) = stated.recv() {
                scope.stated(&stated.try_iter().last().unwrap_or(first), false);
            }
        };
        let kept = std::thread::Builder::new()
            .name("status-record-writer".to_owned())
            .spawn_scoped(threads, keeper);
        if let Err(error) = kept {
            told(format_args!("status record writer {:?}", error.kind()));
        }
        // The worker of the thread's watch reads the state directory for an ask and publishes the owner's record
        // through the tenure's publisher, so a serving turn waits for no file there. With no watch installed no
        // worker starts. The guard closes the watch's exchange where this scope ends, on return and on unwind:
        // the watch outlives the scope, and a worker that waited for a piece would hold the scope's join.
        let dismissing = super::instants::staffed().map(|staff| {
            let worker = std::thread::Builder::new()
                .name("instant-record-worker".to_owned())
                .spawn_scoped(threads, move || {
                    let publish =
                        |name: &str, bytes: &[u8]| scope.written(name, bytes, Put::Replacing);
                    staff.serve(&scope.dir, &publish);
                });
            match worker {
                Ok(_) => WATCH_WORKERS.set(WATCH_WORKERS.get() + 1),
                Err(error) => told(format_args!("instant record worker {:?}", error.kind())),
            }
            super::instants::dismissing()
        });
        // The owner is `Live`: the writer thread, the operations' wire and the store lane start here.
        let lane = |client: &mut Option<_>| {
            live.set(true);
            let Some(read) = turns.read() else {
                unstarted.set(Some("capture clock".to_owned()));
                return Err(io::ErrorKind::Other.into());
            };
            let spawned = match WRITER_REFUSED.with(|refused| refused.replace(false)) {
                true => Err(io::Error::from(io::ErrorKind::WouldBlock)),
                false => std::thread::Builder::new()
                    .name("open-record-writer".to_owned())
                    .spawn_scoped(threads, writer)
                    .map(drop),
            };
            let writer =
                (spawned.err()).map(|error| format!("open record writer {:?}", error.kind()));
            let wire = match WIRE_REFUSED.with(|refused| refused.replace(false)) {
                true => Err("the client's wire is refused".to_owned()),
                false => Wire::new(
                    (&memory, &pool),
                    (near, net),
                    shard,
                    (gated.seed, &gated.shape.classes),
                ),
            };
            let fault = match (&writer, &wire) {
                (_, Err(why)) | (Some(why), Ok(_)) => Some(why.clone()),
                (None, Ok(_)) => None,
            };
            if let Some(why) = writer {
                *write.borrow_mut() = Write::Done(Err(why));
            }
            if let Some(fault) = fault {
                unstarted.set(Some(fault));
                return Err(io::ErrorKind::Other.into());
            }
            *serving.borrow_mut() = Some(wire.map(|wire| Serving {
                wire,
                server: None,
                ended: Vec::with_capacity(1),
                drain: None,
                drained: false,
                cut: None,
                endings: None,
            }));
            // `read` was taken at the top of this closure, ahead of the writer, the wire and the lane's start:
            // a reading that fails there leaves no started lane to end ahead of the driver's stop. The
            // incarnation takes it for the duties' build behind a lane that started, so the lane's startup falls
            // inside the capture ceiling, and a clock that fails during the startup is read by the first serving
            // turn. A lane that fails to start leaves the next reading, the teardown's first, to the clock that
            // latches a failure.
            let started = match LANE_REFUSED.with(|refused| refused.replace(false)) {
                true => Err(io::Error::from(io::ErrorKind::WouldBlock)),
                false => Lane::start(&gate, threads, client, storage, storage.recovery.cpus),
            };
            if started.is_ok() {
                LANE_STARTS.set(LANE_STARTS.get() + 1);
                sampled.set(Some(read));
            }
            started
        };
        let gates = (&gate, StandbyGate::qualified());
        // The gated owner runs under no supervisor that keeps a restart's request to retire: its intake refuses,
        // and the request comes back in the incarnation's end.
        let starts = (vet, lane, opened, |_: incarnation::Retiring| false);
        let published = |name: &str, bytes: &[u8]| scope.written(name, bytes, Put::Replacing);
        let open_writes = super::cut::armed_here().map(|armed| armed.open_writes);
        let incarnated = incarnate(
            gates,
            incarnation,
            now,
            starts,
            |owner, duties, now| {
                dutied.set(true);
                if let Some(most) = open_writes {
                    owner.bound_open_writes(most);
                }
                if let Some(status) = link.status.take() {
                    latest.set(Some(status));
                    let _ = state.send(status);
                }
                super::takeover::turned();
                super::handoff::turned(|| super::handoff::Turn {
                    now_us: now,
                    views: duties.views(),
                    exits: duties.roll_active(),
                    transfer: owner.transfer(),
                    session: accepted.get().map(|(_, _, (_, session))| session),
                    lock,
                    inputs: &inputs,
                    link: &link,
                });
                installed.set(owner.recovery_report().warm.installed);
                let mut serving = serving.borrow_mut();
                let mut write = write.borrow_mut();
                let mut ran = || {
                    let serving = match serving.as_mut() {
                        Some(Ok(serving)) => serving,
                        Some(Err(why)) => return Some(Exit::Fault(why.clone())),
                        None => return Some(Exit::Fault("operations".to_owned())),
                    };
                    if let Write::Done(Err(why)) = &*write {
                        return Some(Exit::Fault(why.clone()));
                    }
                    let (open, fresh, session) = accepted.get()?;
                    if scope.recovered.get().is_none() {
                        let recovery = match (open, restarting.get()) {
                            (Opened::Warm, Some(_)) => {
                                let loaded = crate::host::serve::tests::loaded_record(owner);
                                let loaded = loaded.zip(owner.warm_layout());
                                let seal = super::super::cell::binding::seal(storage);
                                let counted = (loaded.zip(seal)).and_then(|(loaded, seal)| {
                                    replayed.counted((&loaded.0, &loaded.1), seal)
                                });
                                let Some(counted) = counted else {
                                    return Some(Exit::Fault("replayed records".to_owned()));
                                };
                                let warm = owner.recovery_report().warm;
                                let (installed, omitted) = (warm.installed, warm.omitted);
                                json!({"installed": installed, "omitted": omitted, "replayed": counted})
                            }
                            _ => {
                                replayed.ended();
                                Value::Null
                            }
                        };
                        let _ = scope.recovered.set(recovery);
                    }
                    let refused = || owner.authority_report().refusal.is_some();
                    if let Err(why) = serving.turn(&gated, storage, now) {
                        return Some(Exit::Fault(why));
                    }
                    let stopped = || gated.stopped() || crate::host::serve::ended(owner).is_some();
                    super::instants::turned(|| {
                        let reported = owner.report();
                        super::instants::Turn {
                            now_us: now,
                            acts: serving.wire.counts(),
                            report: owner.volume_report(),
                            table_commands: u64::from(reported.retained.commands),
                            capture_lost: (reported.lane_lost, reported.capture_lost),
                            storage,
                            session: session.1,
                            held_invalidations: owner.held_invalidations(),
                            ending: duty_ended.get() || serving.drain.is_some(),
                            stopped: &stopped,
                            refused: &refused,
                            publish: &published,
                        }
                    });
                    match *write {
                        Write::Idle => {
                            let checkpoint = (duties.open() == Open::Opened)
                                .then(|| owner.report_entry(now, &duties.observed()))
                                .flatten()
                                .and_then(|entry| entry.checkpoint);
                            let named = first_publish_committed(checkpoint, session.1);
                            if named && !turns.failed() && serving.wire.ready() {
                                observed.set(Some(now));
                                let line = gated.successor.map(|taking| {
                                    taking.line(&Stated {
                                        run: &scope.run,
                                        cycle: scope.cycle,
                                        ordinal: scope.ordinal,
                                        instance: &gated.local.binding.instance,
                                        pair,
                                        open: open.word(),
                                        code: &open_code(open, fresh),
                                        session: Some(session),
                                    })
                                });
                                let stated = clock::Stated::of(
                                    &owner.volume_report().clock,
                                    &owner.recovery_report(),
                                );
                                let of = (open, fresh, session);
                                let loaded =
                                    (open == Opened::Warm).then(|| duties.loaded_from(owner));
                                let loaded = loaded.flatten().map(Named::from);
                                let accepted = (now, of, line, stated, loaded);
                                *write = match submit.send(accepted) {
                                    Ok(()) => Write::Running,
                                    Err(_) => Write::Done(Err("open record writer".to_owned())),
                                };
                            }
                        }
                        Write::Running => {
                            if let Some(done) = polled(&reported) {
                                let faulted = done.as_ref().err().cloned();
                                *write = Write::Done(done);
                                if let Some(why) = faulted {
                                    return Some(Exit::Fault(why));
                                }
                                match serving.listen(&gated, scope, session.1) {
                                    Err(why) => return Some(Exit::Fault(why)),
                                    Ok(true) => (gated.opened)(),
                                    Ok(false) => {}
                                }
                            }
                        }
                        Write::Done(_) => {}
                    }
                    None
                };
                let hooked = ran();
                halt.store(gated.stop.load(Ordering::Acquire), Ordering::Release);
                hooked
            },
            release,
            // A park of the gated owner ends at once and stores `halt` at every call. `release` and a refused open
            // store it ahead of a park; a standby's wait, whose view period this is, ends `Stopped` at its first
            // call with no role read of its own.
            |_| {
                PARKING.with(|hook| {
                    if let Some(hook) = hook.borrow_mut().as_mut() {
                        hook();
                    }
                });
                if !waiting.replace(false) {
                    halt.store(true, Ordering::Release);
                }
                true
            },
        );
        // The volume was released inside `incarnate`, by `release`. The status thread's sender and the exchange of
        // the watch's worker close here, so each thread ends behind the piece it has and the scope's join waits
        // for that one piece and for no clock.
        drop((submit, state, dismissing));
        let mut write = write.into_inner();
        if let Write::Running = write {
            let lost = |_| Err("open record writer".to_owned());
            write = Write::Done(reported.recv().unwrap_or_else(lost));
        }
        (incarnated, write)
    });
    let incarnation::Ending {
        exit,
        role: read,
        left,
        open: outcome,
        fallback,
        unpublished,
        stopped: released,
        client,
        refusal: class,
        unreceived: _,
        counted: _,
        passes: _,
    } = incarnated;
    let waited = matches!(
        (&exit, &outcome),
        (Exit::Stopped, Opening::Refused(Cause::Exit(Exit::Stopped)))
    );
    if read == Some(Role::Unnamed) && waited {
        return Err(clocked(Ending::clean(WAITS)));
    }
    let last = link.status.take();
    PARKED.set(Some((left, last)));
    if let Some(status) = last.or(handed.get().flatten()).or(latest.get()) {
        scope.stated(&status, true);
    }
    if fallback.is_some() {
        UNBROUGHT_EXIT.set(Some(exit.clone()));
    }
    let released = match released {
        incarnation::Stopped::Custody(released) => released,
        incarnation::Stopped::Nothing(_) => Ok(()),
    };
    if let Opening::Refused(cause) = outcome {
        let exit = unstarted.take().map_or(exit, Exit::Fault);
        let ending = refused(
            (&exit, cause, class),
            (barred.borrow_mut().take(), released),
            (fallback, unpublished, handed.get()),
        );
        let taken = || gated.successor?.refusal(&status, turns.now());
        let ending = Ending {
            reason: ending.reason.or_else(taken),
            ..ending
        };
        let Write::Done(Err(why)) = write else {
            return Err(clocked(ending));
        };
        let (code, reason) = refusal(Some(Err(why)), &exit);
        return Err(clocked(Ending {
            code,
            reason,
            ..ending
        }));
    }
    let Some((open, fresh, session)) = accepted.get() else {
        return Err(clocked(Ending::behind(exit_code(&exit), released)));
    };
    let (code, installed, observed) = (open_code(open, fresh), installed.get(), observed.get());
    // Behind an accepted open the duties hold the store lane, so a client that did not come back means the lane's
    // end unwound: no read answers whether the record names the tenure, and the tenure is no clean one.
    let client = client.filter(|_| !LANE_END_UNWOUND.with(|unwound| unwound.replace(false)));
    let lane_unwound = client.is_none();
    let named_at_end = match (&write, client) {
        (_, None) => Err(LANE_UNWOUND.to_owned()),
        (Write::Done(Ok(())), _) => Ok(false),
        (_, Some(mut client)) => (client.read::<ShardRecord>(Key::Shard(shard)))
            .map_err(|error| format!("first publish read {}", store_code(&error)))
            .map(|read| first_publish_committed(read.value().checkpoint, session.1)),
    };
    let written = match write {
        Write::Done(done) => Some(done),
        Write::Idle | Write::Running => None,
    };
    if !matches!(written, Some(Ok(()))) {
        // A turn that saw the tenure's first Publish is its witness: the start's record states the Publish from
        // that turn whatever the end's read answers, since the read can fail, the client can be lost and the
        // record can name a later pointer by then. The read's error stands beside the record's. The read alone
        // answers for a Publish that no turn saw.
        let record = match (observed, named_at_end) {
            (Some(turn_us), read) => {
                let restated = scope.start(named, &seeded, Some(Some(turn_us))).err();
                joined(restated, read.err())
            }
            (None, Ok(true)) => scope.start(named, &seeded, Some(turns.read())).err(),
            (None, Ok(false)) => None,
            (None, Err(why)) => Some(why),
        };
        let (code, reason) = refusal(written, &exit);
        return Err(clocked(Ending {
            reason,
            record,
            ..Ending::behind(code, released)
        }));
    }
    Ok(Tenured {
        open,
        code,
        reason: None,
        ended: ended_of(&exit, turns.failed(), lane_unwound),
        stopped: self::stopped(released),
        installed,
        record: Recorded::Unresolved,
        start_unsettled: false,
    })
}

/// What an accepted tenure records of a store lane whose end unwound.
const LANE_UNWOUND: &str = "the store lane's end unwound";

/// How an accepted tenure's end reads: `None` for a stop request with a readable clock and a store lane that
/// ended, and otherwise the clock's failure and the exit's detail, then the lane's end where it unwound. A tenure
/// whose lane's end unwound never reads as a clean one.
fn ended_of(exit: &Exit, clock_failed: bool, lane_unwound: bool) -> Option<String> {
    let detail = |exit: &Exit| match exit {
        Exit::Fault(reason) => format!("Exit::Fault: {reason}"),
        exit => format!("Exit::{exit:?}"),
    };
    let ended = match (exit, clock_failed) {
        (Exit::Stopped, true) => Some("clock".to_owned()),
        (exit, true) => Some(format!("clock, {}", detail(exit))),
        (Exit::Stopped, false) => None,
        (exit, false) => Some(detail(exit)),
    };
    joined(ended, lane_unwound.then(|| LANE_UNWOUND.to_owned()))
}

/// Puts back the hook the thread held for the points inside an incarnation, when a tenure returns or unwinds.
struct Replanted(Option<incarnation::Planted>);

impl Drop for Replanted {
    fn drop(&mut self) {
        incarnation::AT.with(|at| *at.borrow_mut() = self.0.take());
    }
}

enum Write {
    Idle,
    Running,
    Done(Result<(), String>),
}

/// `Serving` turns the operations behind `Duties::turn` and answers the channel once [`Serving::listen`] bound it.
/// A stop request closes the channel's intake; the drain then waits for the operation in flight and an idle suffix
/// inside its window, and raises the serving loop's stop. Under a start whose words arm the endings record, a
/// turn writes the line of each fill and invalidation it settled at its end, behind the channel's own turn.
struct Serving<'m, 'c> {
    wire: Wire<'m, 'c>,
    /// `Server` stores the socket's path under `Scope::dir` and, on drop, retires the entry at that path where it
    /// is still the entry the server opened right behind its bind, ignoring the result; an entry put there later
    /// stays.
    server: Option<Server>,
    ended: Vec<(u64, Outcome)>,
    drain: Option<Drain>,
    drained: bool,
    cut: Option<String>,
    /// The tenure's endings record, from the bind of the channel on, where `Gated::endings` arms it.
    endings: Option<endings::Record>,
}

impl Serving<'_, '_> {
    fn listen(
        &mut self,
        gated: &Gated<'_>,
        scope: &Scope<'_>,
        session: u64,
    ) -> Result<bool, String> {
        if self.drain.is_some() {
            return Ok(false);
        }
        let desk = Desk::new(&scope.run, scope.cycle, session);
        let bound = Server::bind(&scope.dir, desk);
        self.server = Some(bound.map_err(|error| format!("socket {:?}", error.kind()))?);
        self.endings = gated.endings.map(|_| {
            let of = (scope.run.as_str(), scope.cycle);
            endings::Record::new(&scope.dir, of, scope.ordinal, session)
        });
        Ok(true)
    }

    /// One serving turn, and behind it the lines of the ends it settled, and of an end its poll decided where
    /// it returns the operations' fault: each is appended and synced at the turn's end, whatever the turn
    /// returns. A turn that ran the channel has given the stream a settled act's reply, as much of it as the
    /// stream took, ahead of that act's line; a turn whose drain stood ahead of the channel queues a reply that
    /// the drain's end drops, and a turn that returns the fault queues none.
    fn turn(
        &mut self,
        gated: &Gated<'_>,
        storage: &Storage<TestPlatform>,
        now: u64,
    ) -> Result<(), String> {
        let turned = self.settled(gated, storage, now);
        if let (Some(record), Some(create)) = (self.endings.as_mut(), gated.endings) {
            record.written(create);
        }
        turned
    }

    fn settled(
        &mut self,
        gated: &Gated<'_>,
        storage: &Storage<TestPlatform>,
        now: u64,
    ) -> Result<(), String> {
        let latching = self.drain.is_none() && gated.requested.load(Ordering::Acquire);
        self.wire.at(now);
        self.wire.poll();
        DOMAIN.with(|domain| {
            if let Some(domain) = domain.borrow_mut().as_mut() {
                domain(storage.domain_report());
            }
        });
        if latching {
            self.drain = Some(Drain::from((gated.clock_us)(), gated.limit_s));
        }
        if let Some(failure) = self.wire.failed() {
            // The poll that failed may have ended an act ahead of its failure: that end has its line.
            if let Some(record) = self.endings.as_mut()
                && let Some(ended) = self.wire.take_ending()
            {
                record.ended(ended, (gated.clock_us)());
            }
            return Err(format!("operations {failure}"));
        }
        let at_us = (gated.clock_us)();
        self.wire.settle(&mut self.ended);
        for (_, outcome) in self.ended.drain(..) {
            let verified = self.wire.take_verified();
            let stamp = (at_us.filter(|_| verified.is_some())).map(|at_us| Stamp {
                at_us,
                host_time: (gated.timed)(),
            });
            let refused_as = self.wire.take_refused_as();
            if let Some(server) = self.server.as_mut() {
                server.stating(refused_as);
                server.ended(outcome, verified, stamp);
            }
            if let Some(record) = self.endings.as_mut()
                && let Some(ended) = self.wire.take_ending()
            {
                record.ended(ended, at_us);
            }
        }
        if self.drain.is_none() {
            if let Some(server) = self.server.as_mut().filter(|_| (gated.intake)()) {
                let listened = server.turn(&mut self.wire);
                listened.map_err(|error| format!("socket {:?}", error.kind()))?;
            }
            if !gated.requested.load(Ordering::Acquire) {
                return Ok(());
            }
            self.drain = Some(Drain::from((gated.clock_us)(), gated.limit_s));
        }
        let Some(drain) = self.drain.as_ref().filter(|_| !self.drained) else {
            return Ok(());
        };
        let idle = storage.with_suffix(|log| log.idle()).unwrap_or(false);
        if let Some(drained) = drain.step((gated.clock_us)(), self.wire.in_flight(), idle) {
            self.cut = drained.err();
            self.drained = true;
            self.server = None;
            gated.stop.store(true, Ordering::Release);
        }
        Ok(())
    }

    fn reads_the_close(&self) -> bool {
        self.drained && self.cut.is_none()
    }

    fn closed(&self, now: Option<u64>) -> Option<String> {
        match (&self.cut, &self.drain) {
            (Some(cut), _) => Some(cut.clone()),
            (None, Some(drain)) if self.drained => drain.closed(now).err(),
            (None, Some(_)) => Some("the serving loop ended ahead of the drain".to_owned()),
            (None, None) if self.server.is_some() && !super::handoff::withdrew() => {
                Some("the serving loop ended with no drain".to_owned())
            }
            (None, None) => None,
        }
    }
}

/// Both deadlines use the cell clock reading from the turn that first observes the stop request.
pub(super) struct Drain {
    drain_us: Option<u64>,
    checkpoint_us: Option<u64>,
}

impl Drain {
    pub(super) fn from(seen: Option<u64>, limit_s: u64) -> Self {
        let end = |us_per_limit_s: u64| {
            let window = limit_s.checked_mul(us_per_limit_s);
            (window.zip(seen)).and_then(|(window, seen)| seen.checked_add(window))
        };
        Self {
            drain_us: end(DRAIN_US_PER_LIMIT_S),
            checkpoint_us: end(CHECKPOINT_US_PER_LIMIT_S),
        }
    }

    /// `step` returns a cut if `drain_us` or `now` is unknown, or if `now >= drain_us`; `Ok` for an empty drain over
    /// an idle suffix; and `None` otherwise.
    pub(super) fn step(
        &self,
        now: Option<u64>,
        in_flight: usize,
        idle: bool,
    ) -> Option<Result<(), String>> {
        if !(self.drain_us.zip(now)).is_some_and(|(end, now)| now < end) {
            let cut = match (in_flight, idle) {
                (0, false) => "the suffix stayed open",
                (0, true) => "the drain's deadline passed or is unknown",
                _ => "an operation stayed in flight",
            };
            return Some(Err(cut.to_owned()));
        }
        (in_flight == 0 && idle).then_some(Ok(()))
    }

    pub(super) fn closed(&self, now: Option<u64>) -> Result<(), String> {
        match (self.checkpoint_us, now) {
            (None, _) => Err("the checkpoint's deadline is unknown".to_owned()),
            (Some(_), None) => Err("the clock is unreadable at the checkpoint".to_owned()),
            (Some(end), Some(now)) if now < end => Ok(()),
            (Some(_), Some(_)) => Err("the checkpoint's deadline passed".to_owned()),
        }
    }
}

fn polled(reported: &mpsc::Receiver<Result<(), String>>) -> Option<Result<(), String>> {
    match reported.try_recv() {
        Ok(written) => Some(written),
        Err(mpsc::TryRecvError::Empty) => None,
        Err(mpsc::TryRecvError::Disconnected) => Some(Err("open record writer".to_owned())),
    }
}

#[path = "owner_refused_tests.rs"]
mod refused_tests;
