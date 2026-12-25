//! One tenure of a cache owner built by hand from the product's parts, over a rig of the cell.
//!
//! Invariants:
//!
//! - DUTIES-OWN-PASS: the tenure hands the duties a capture policy and turns them. It starts, steps and publishes no
//!   pass, so a checkpoint of the tenure's session that the owner's report names comes from a Publish that the
//!   duties' own pass submitted to the lane.
//! - LANE-APART: the lane takes the store's one client before the first serving turn. On a thread that leaves
//!   `INLINE_RECOVERY` unset the lane runs on a thread of its own, and so do the recovery helpers that encode a cut.
//! - SEED-ONCE: the tenure creates the shard and the volume record, and a store that holds either refuses it. Every
//!   tenure therefore starts fresh and opens cold.
//! - PAIR-BEFORE-CONNECT: the connect starts the rig's driver only where the host-local record holds the pair that
//!   the adapter's driver issues as.
//! - CONTAINED-OR-STOPPED: a tenure that ends returns behind the stop of its driver. A failure with a driver or a
//!   command table that may still reach the arena leaves both with the rig (`CellRig::contain`), names its cause and
//!   reads unproven: the caller keeps the arena mapped.
//!
//! The tenure starts its driver by `CellRig::driver`, the one start that both trees the module is built in hold. Over
//! a bound volume that start reads the canary ahead of the fence, so a volume that another pair holds reserved
//! refuses the tenure at its connect.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::num::NonZeroU16;
use std::sync::atomic::AtomicBool;

use super::super::cell::owner::{CellRig, Cut};
use super::super::gated::owner::{BOUNDS, WINDOW_US, boot_ticks};
use super::super::gated::sizing::INTERVALS;
use super::host_form;
use super::sizing::Plan;
use crate::bind::FreshRecords;
use crate::failover::attachments::InstanceId;
use crate::failover::bounds::Bounds;
use crate::failover::evidence::Pair;
use crate::failover::fresh::Refusals;
use crate::failover::poll::Holder;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{
    Ancestry, AttachmentEvent, CreationSource, ERA, EXECUTION, EventKind, Execution, Layout,
    Lineage, NamedCheckpoint, Namespace, Reach, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::report::{Captures, RecoveryStatus};
use crate::failover::restart::LocalSource;
use crate::host::duties::{Periods, Records};
use crate::host::fencer::Fencer;
use crate::host::recover::{Reached, Recovery, Role, Sources};
use crate::host::serve::{Attachment, Custody, Endpoint, Served};
use crate::host::{Duties, Exit, HostGate, Inputs, Lane};
use crate::net::ownership::{Shard, ShardGeneration};
use crate::net::{Keys, PacketPool, owner_tests};
use crate::storage::device::spdk::connect::ConnectError;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::page_coverage::page_len;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::store::{Client, Key, Store, WatermarkLog};
use crate::storage::{
    BootClock, Disk, EngineBudget, PoolKind, ReservationLimits, ServingClock, SpdkAttachError,
};

const REPORT_PERIOD_US: u64 = 100_000;
/// The record view's period and, by the default of [`Periods::new`], the suffix step's. The log refuses a record that
/// would pass the certified end by more than the 64 blocks of [`BOUNDS`], and a step alone moves that end. A fill can
/// take a block of its own, so the tenure acknowledges at most 1,280 fills a second, and the owner refuses the rest.
const VIEW_US: u64 = 50_000;
/// The duties list no attachments here; the period and its deadline fill `Periods`.
const LISTING_US: u64 = 1_000_000;
const LISTING_DEADLINE_US: u64 = 5_000;
const STORE_DEADLINE_US: u64 = 5_000;
/// The bound of the open, from the recovery's start to `Live`, and the bound of the teardown's drain.
const PATIENCE_US: u64 = 10_000_000;
/// The control buffers of the receive pool: one batch of the endpoint.
const CONTROL_BUFFERS: u32 = 8;
const PACKET_LEN: u32 = 16_384;

/// What the owner takes of a rig's driver: the driver as the fencer connects it, the pair it issues reservation
/// commands as, and its limits.
pub(super) trait Adapter<'a, R: CellRig<'a>> {
    type Disk: Disk;

    /// Both timeouts are microseconds of the turn clock.
    fn limits(&self) -> ReservationLimits;

    fn pair(&self) -> Pair;

    fn wrap(&self, disk: R::Disk) -> Self::Disk;

    fn unwrap(&self, disk: Self::Disk) -> R::Disk;
}

/// What a serving turn shows its watch, behind the duties' turn.
pub(super) struct Turn<'t> {
    /// The tenure's session.
    pub(super) session: u64,
    /// The duties' counts of refused and abandoned captures.
    pub(super) captures: Captures,
    named: &'t dyn Fn() -> Option<NamedCheckpoint>,
}

impl Turn<'_> {
    /// The checkpoint in the owner's report entry, which the last record view read. Each call builds an entry.
    pub(super) fn checkpoint(&self) -> Option<NamedCheckpoint> {
        (self.named)()
    }
}

/// The turn clock, the boot clock in microseconds. Each reading services the rig's device and sets the storage's
/// clock.
struct Turns<'r, 'm, R> {
    rig: &'r RefCell<&'m mut R>,
    platform: &'r TestPlatform,
    last: Cell<u64>,
}

impl<'a, R: CellRig<'a>> Turns<'_, '_, R> {
    fn now(&self) -> u64 {
        self.rig.borrow_mut().service();
        let ticks = boot_ticks().expect("the boot clock reads");
        self.platform.ticks(&[Some(ticks)]);
        self.last.set(self.last.get().max(ticks / 1_000));
        self.last.get()
    }
}

impl<'a, R: CellRig<'a>> ServingClock for Turns<'_, '_, R> {
    fn now_us(&self) -> Option<u64> {
        Some(self.now())
    }
}

/// The bounds and the periods of a tenure over a driver of `limits`.
///
/// # Errors
///
/// The cut names the refusal of either.
pub(super) fn timed(limits: ReservationLimits) -> Result<(Bounds, Periods), Cut> {
    let bounds = Bounds::new(
        limits.registrants(),
        1,
        WINDOW_US,
        limits.report_timeout(),
        REPORT_PERIOD_US,
        0,
    )
    .map_err(|error| Cut::new(format!("bounds: {error:?}")))?;
    let deadlines = (STORE_DEADLINE_US, LISTING_DEADLINE_US);
    let periods = Periods::new(&bounds, VIEW_US, LISTING_US, deadlines)
        .map_err(|error| Cut::new(format!("periods: {error:?}")))?;
    Ok((bounds, periods))
}

/// The duties of a serving tenure of `plan` over `lane`, with the plan's capture policy counted from `now_us`.
///
/// # Errors
///
/// The text names the refusal of the policy, or of the duties to run captures under it.
pub(super) fn capturing<'l, S: Store, L: WatermarkLog>(
    gate: &HostGate,
    lane: Lane<'l, S, L, TestPlatform>,
    (holder, periods): (Holder, Periods),
    (plan, now_us): (&Plan, u64),
) -> Result<Duties<'l, S, L, TestPlatform>, String> {
    let policy = plan.policy(now_us)?;
    let records = Records {
        holder,
        instance: &|_| None,
    };
    let gates = (gate, StandbyGate::qualified());
    Duties::new(gates, lane, records, None, BOUNDS, periods)
        .capturing(policy, EngineBudget::unlimited())
        .map_err(|refused| format!("capturing: {:?}", refused.cause))
}

/// Creates the shard and the volume record of a tenure's start, and returns the reach the shard record states. The
/// tenure acknowledges no invalidation, so it writes no coverage entry, and one page suffices for any population:
/// each page more is one more fence write at the open. The page's cap takes the intervals of one key.
fn seed<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    (shard, holder, namespace): (Shard, &Holder, Namespace),
    layout: Layout,
) -> Result<Reached, Cut> {
    let page_cap = u32::try_from(page_len(INTERVALS)).expect("a page of a few entries");
    let record = ShardRecord {
        shard,
        generation: ShardGeneration::new(1).expect("generation 1"),
        active: holder.volume,
        owner: holder.host,
        attempts: 0,
        spare: None,
        checkpoint: None,
        cut: 0,
        pages: NonZeroU16::MIN,
        page_cap: page_cap.try_into().expect("a page holds bytes"),
        namespace,
        ancestry: Ancestry::default(),
        standby: None,
        reach: Reach::Shared,
        label: None,
        binding: None,
    };
    let volume = VolumeRecord {
        volume: holder.volume,
        state: VolumeState::Active,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout,
        next: 1,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: vec![AttachmentEvent {
            seq: 0,
            kind: EventKind::Attach,
            host: holder.host,
            era: ERA,
            instance: Some(holder.instance),
        }],
        shard: None,
    };
    let reached = Reached::of(&record, Execution::new([0; EXECUTION]));
    client
        .create_shard(record)
        .and_then(|_| client.create(Key::Volume(holder.volume), volume))
        .map(|_| reached)
        .map_err(|error| Cut::new(format!("store: {error:?}")))
}

/// Runs one tenure of `plan` over `rig` until `stop` is set or an exit of its own ends it, and returns the exit
/// behind the driver's stop. A refused lane or capture policy ends it at its first turn as an [`Exit::Fault`], so a
/// tenure that served to its stop is one that returns [`Exit::Stopped`]. The store is the soak's file store under the
/// state directory that `local`'s lock holds, whose client the lane thread can own. Each serving turn calls `watch`
/// behind the duties' turn, on this thread.
///
/// # Errors
///
/// The cut names the refused step. One from the connect on, a refused recovery or bring-up among them, reads
/// unproven, with what it held left to the rig: the tenure makes no second try and no cold fallback. A driver whose
/// stop fails reads unproven too, with the rig's words.
pub(super) fn tenure<'a, R, W>(
    rig: &mut R,
    adapter: &W,
    (plan, mut local): (&Plan, FreshRecords<'_>),
    stop: &AtomicBool,
    mut watch: impl FnMut(&Turn<'_>),
) -> Result<Exit, Cut>
where
    R: CellRig<'a>,
    W: Adapter<'a, R>,
{
    let gate = HostGate::qualified();
    let limits = adapter.limits();
    let (bounds, periods) = timed(limits)?;
    let storage = plan.storage().map_err(Cut::new)?;
    let config = plan.endpoint().map_err(Cut::new)?;
    let lock = local.lock;
    let (mut client, (shard, host, namespace)) =
        crate::soak::gated_client(lock).map_err(Cut::new)?;
    let holder = Holder {
        volume: VolumeId::new(&local.binding.volume).ok_or_else(|| Cut::new("binding: volume"))?,
        host,
        instance: InstanceId::new(&local.binding.instance)
            .ok_or_else(|| Cut::new("binding: instance"))?,
    };
    let inputs = Inputs::new(shard, holder, bounds, limits, INTERVALS)
        .ok_or_else(|| Cut::new("limits: they disagree with the bounds"))?;
    let reached = seed(&mut client, (shard, &holder, namespace), plan.layout)?;
    let windows = config.put.puts * config.put.window;
    let packets = owner_tests::packet_arena(windows + CONTROL_BUFFERS, PACKET_LEN);
    let receive = PacketPool::new(&packets, PoolKind::PacketReceive, CONTROL_BUFFERS)
        .map_err(|error| Cut::new(format!("packets: {error:?}")))?;
    let entries = owner_tests::entries();
    let principals = &owner_tests::PRINCIPALS[..1];

    let (arena, planner) = (rig.arena(), rig.planner());
    let rig = RefCell::new(rig);
    let turns = Turns {
        rig: &rig,
        platform: &storage.platform,
        last: Cell::new(0),
    };
    let (_, transport, _) = crate::net::link::network(64, 8384, 21, [Default::default(); 2]);
    let barred = Cell::new(None);
    let connect = || {
        let pair = adapter.pair();
        let held = LocalSource::local(lock).map(|record| record.pair());
        let driver = match held {
            Ok(held) if held == pair => rig.borrow_mut().driver().map_err(Cut::from),
            other => Err(Cut::new(format!("the local record: {other:?}"))),
        };
        match driver {
            Ok(disk) => Ok((adapter.wrap(disk), pair)),
            Err(cut) => {
                barred.set(Some(cut));
                Err(ConnectError::Attach(SpdkAttachError::Connect))
            }
        }
    };
    let mut plane = crate::failover::sim::Plane {
        listed: BTreeMap::from([(holder.volume, vec![holder.instance.as_str().to_owned()])]),
        down: 0,
    };
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let started = turns.now();
    let recovered = crate::host::recover(
        &gate,
        (Role::Fresh, reached),
        (&inputs, &[]),
        Sources {
            client: &mut client,
            local: &mut local,
            plane: &mut plane,
            refusals: &mut Refusals::default(),
        },
        Fencer::new(&gate, connect, limits, arena, &turns),
        Box::new(BootClock::default()),
        (&mut status, started),
    );
    let tenure = match recovered {
        Recovery::Tenure(tenure) => tenure,
        Recovery::Waits => return Err(Cut::new("recover: the fresh role waits")),
        Recovery::Ended(ended) => {
            let (exit, refusal, barred) = (&ended.exit, ended.refusal, barred.take());
            let what = format!("recover: {exit:?} {refusal:?} {barred:?}");
            rig.borrow_mut().contain(ended);
            return Err(Cut::unproven(what));
        }
    };

    let link = crate::host::link::Link::default();
    let run = crate::host::link::tests::run(std::process::id());
    let mut unwritten = std::io::sink();
    let brought = crate::host::bring_up(
        &gate,
        *tenure,
        Attachment {
            storage: &storage,
            clock: ScriptedClock::trusted(),
            depth: planner.table_depth,
            tick: planner.tick,
        },
        Endpoint {
            config,
            keys: Keys {
                principals,
                entries: &entries[..1],
                epoch: 1,
                put: principals,
            },
            transport,
            receive: &receive,
        },
        &mut EngineBudget::new(planner.budget),
        None,
        || {
            let now = turns.now();
            // The withdrawal ends a bring-up that would wait for a device without end.
            if now - started > PATIENCE_US {
                storage.withdraw();
            }
            now
        },
        host_form::handover((holder, shard, run), (&link.status, &mut unwritten), status),
    );
    let owner = match brought {
        Ok(owner) => owner,
        Err(unbrought) => {
            let open = match &unbrought.custody {
                Custody::Owner(owner) => Some(owner.open_reason()),
                Custody::Driver { .. } | Custody::Volume { .. } => None,
            };
            // The exit of a refused setup step or attach is a fault that holds the refusal's text.
            let what = format!("bring-up: {:?} {open:?}", unbrought.exit);
            rig.borrow_mut().contain(unbrought);
            return Err(Cut::unproven(what));
        }
    };

    let session = owner.tenure().get();
    std::thread::scope(|threads| {
        let mut duties = host_form::lane(&gate, threads, client, &storage, storage.recovery.cpus)
            .map_err(|error| format!("lane: {error:?}"))
            .and_then(|lane| capturing(&gate, lane, (holder, periods), (plan, turns.now())));
        let served = crate::host::serve(
            &gate,
            owner,
            stop,
            || turns.now(),
            |owner, now| {
                let duties = match &mut duties {
                    Ok(duties) => duties,
                    Err(why) => return Some(Exit::Fault(why.clone())),
                };
                let exit = duties.turn(owner, now);
                watch(&Turn {
                    session,
                    captures: duties.captures(),
                    named: &|| owner.report_entry(now, &duties.observed())?.checkpoint,
                });
                exit
            },
            &mut std::io::sink(),
            PATIENCE_US,
        );
        // The driver stops ahead of the lane's end, which waits for the running job and joins the thread.
        let ended = match served {
            Served::Ended { exit, shutdown } => rig
                .borrow_mut()
                .stop_driver(adapter.unwrap(shutdown.disk))
                .map(|()| exit)
                .map_err(|cut| Cut::unproven(cut.what)),
            Served::Kept { ending, kept } => {
                let what = format!("shutdown: {ending:?} {:?}", kept.1);
                rig.borrow_mut().contain(kept);
                Err(Cut::unproven(what))
            }
        };
        drop(duties.map(Duties::end));
        ended
    })
}
