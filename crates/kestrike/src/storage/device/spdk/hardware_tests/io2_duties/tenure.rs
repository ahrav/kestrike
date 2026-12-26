//! One tenure of a cache owner built by hand from the product's parts, over a rig of the cell.
//!
//! Invariants:
//!
//! - DUTIES-OWN-PASS: the tenure hands the duties a capture policy and turns them. It starts, steps and publishes no
//!   pass, so a checkpoint of the tenure's session that the owner's report names comes from a Publish that the
//!   duties' own pass submitted to the lane.
//! - LANE-APART: the lane takes the store's one client before the first serving turn, on a thread of its own, and the
//!   recovery helpers that encode a cut run on theirs. The tenure refuses a thread that sets `INLINE_RECOVERY` or
//!   `PARK_RECOVERY`, which would run either on the owner's thread. In a test build the owner can still wait for a
//!   running job of the capture pool, an encode or the discard of a pass's leftovers: a poll of a pool started under
//!   the default `helpers::WAIT` waits for that job's end, for up to 60 seconds a poll. While it waits, the owner
//!   serves no request, adopts no view and reads no stop. A span timed on this tenure therefore holds a wait that the
//!   shipped poll lacks, and this module holds no timed span.
//! - CHECKED-AHEAD: the thread, the rig and the records are held to what the tenure asks of them before it writes a
//!   record or starts a driver: no earlier driver left with the rig, the rig's device bound to the records' volume, the
//!   adapter's pair in the host-local record, a cap, a command table and an arena that carry the plan, and a state
//!   directory with no store in it.
//! - SEED-ONCE: the tenure makes the store's directory, its watermark log, its shard and its volume record. A state
//!   directory that holds a store refuses it, whatever that store holds, so every tenure starts fresh and opens cold.
//!   The file store's own locks keep other clients out. A process that takes neither of them can put a log into the new
//!   directory between the open's look and its first write, and the open replaces it.
//! - PAIR-BEFORE-CONNECT: the connect starts the rig's driver only where the host-local record, read again there, holds
//!   the pair that the adapter's driver issues as and the binding of the tenure's records.
//! - PASS-OR-FAULT: a tenure whose duties stand at a bound of the plan's layout, its checkpoint slots spent among them,
//!   ends as a fault. Without that it would serve on with no pass and stop clean.
//! - CONTAINED-OR-STOPPED: a tenure returns behind the stop of its driver, also where a refused step hands the driver
//!   back with no command under way. A driver or a command table that may still reach the arena stays with the rig
//!   (`CellRig::contain`), and the cut reads unproven: the caller keeps the arena mapped.
//!
//! The tenure starts its driver by `CellRig::driver`, the one start that both trees the module is built in hold. Over
//! a bound volume that start reads the canary ahead of the fence, so a volume that another pair holds reserved
//! refuses the tenure at its connect.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::num::NonZeroU16;
use std::sync::atomic::AtomicBool;

use super::super::cell::owner::{CellRig, Cut, MARKED, condemned_at_draw};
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
use crate::host::fencer::{Fencer, Release};
use crate::host::link::StatusCell;
use crate::host::recover::{Reached, Recovery, Role, Sources};
use crate::host::serve::{Attachment, Custody, Endpoint, Served};
use crate::host::{Duties, Exit, HostGate, Inputs, Lane};
use crate::net::ownership::{Shard, ShardGeneration};
use crate::net::{Keys, PacketPool, owner_tests};
use crate::soak::STORE_DIR;
use crate::storage::device::spdk::connect::ConnectError;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::page_coverage::page_len;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::store::{Client, Key, Store, WatermarkLog};
use crate::storage::{
    BootClock, Disk, EngineBudget, INLINE_RECOVERY, PARK_RECOVERY, PoolKind, ReservationLimits,
    ServingClock, SpdkAttachError, contain,
};

const REPORT_PERIOD_US: u64 = 100_000;
/// The record view's period and, by the default of [`Periods::new`], the suffix step's. The log refuses a record that
/// would pass the certified end by more than the 64 blocks of [`BOUNDS`], and a step alone moves that end, so the
/// journal takes at most 64 blocks a period, 1,280 a second. A step that is due behind a certificate, or that leaves
/// the reserved end where it stands, admits fewer. Fills that share a block count once, and fills of a block each are
/// acknowledged at that rate at the most; the owner refuses the rest.
const VIEW_US: u64 = 50_000;
/// The duties list no attachments here; the period and its deadline fill `Periods`.
const LISTING_US: u64 = 1_000_000;
const LISTING_DEADLINE_US: u64 = 5_000;
const STORE_DEADLINE_US: u64 = 5_000;
/// The bound of the open, from the recovery's start to `Live`, which the fencer's clock and the bring-up each hold, and
/// the bound of the teardown's drain.
const PATIENCE_US: u64 = 10_000_000;
const PACKET_LEN: u32 = 16_384;

thread_local! {
    /// While set, the count of this thread's [`Turns::own`] readings that read ahead of the one that fails.
    pub(super) static UNREAD: Cell<Option<u32>> = const { Cell::new(None) };
}

/// What the owner takes of a rig's driver: the driver as the fencer connects it, the pair it issues reservation
/// commands as, and its limits. It also answers for the rig ahead of the driver.
pub(super) trait Adapter<'a, R: CellRig<'a>> {
    type Disk: Disk;

    /// Both timeouts are microseconds of the turn clock.
    fn limits(&self) -> ReservationLimits;

    fn pair(&self) -> Pair;

    /// Whether `rig` holds an earlier driver whose stop is unproven.
    fn unproven(&self, rig: &R) -> bool;

    /// Holds `rig`'s device to the volume that `local` binds.
    ///
    /// # Errors
    ///
    /// The text names what differs.
    fn binds(&self, rig: &R, local: &FreshRecords<'_>) -> Result<(), String>;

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
    /// The first reading of the open.
    opened: Cell<Option<u64>>,
}

impl<'a, R: CellRig<'a>> Turns<'_, '_, R> {
    /// `None` where the boot clock does not read.
    fn read(&self) -> Option<u64> {
        self.rig.borrow_mut().service();
        let ticks = boot_ticks()?;
        self.platform.ticks(&[Some(ticks)]);
        self.last.set(self.last.get().max(ticks / 1_000));
        Some(self.last.get())
    }

    /// A reading for the bring-up and the serving loop, which each read their clock inside an unwind boundary.
    fn now(&self) -> u64 {
        self.read().expect("the boot clock reads")
    }

    /// A reading that the tenure takes outside those boundaries: its first one, and the one that the capture policy
    /// counts from, behind the bring-up. A case can fail either by [`UNREAD`].
    fn own(&self) -> Result<u64, Cut> {
        let ahead = UNREAD.get();
        UNREAD.set(ahead.and_then(|ahead| ahead.checked_sub(1)));
        let read = if ahead == Some(0) { None } else { self.read() };
        read.ok_or_else(|| Cut::new("the boot clock does not read"))
    }

    /// Whether `now` is past the open's bound.
    fn late(&self, now: u64) -> bool {
        (self.opened.get()).is_some_and(|opened| now - opened > PATIENCE_US)
    }
}

/// The fencer's clock. It reads `None` past the open's bound, which ends the fencer's step.
impl<'a, R: CellRig<'a>> ServingClock for Turns<'_, '_, R> {
    fn now_us(&self) -> Option<u64> {
        self.read().filter(|&now| !self.late(now))
    }
}

/// The bounds and the periods of a tenure over a driver of `limits`.
///
/// # Errors
///
/// The cut names the refusal of either, or a preempt timeout past the authority's window.
pub(super) fn timed(limits: ReservationLimits) -> Result<(Bounds, Periods), Cut> {
    let preempt = limits.preempt_timeout();
    if preempt > WINDOW_US {
        let why = format!("limits: a preempt timeout of {preempt} us passes the window");
        return Err(Cut::new(why));
    }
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

/// Checks of the calling thread, of `rig` and of `local`, ahead of the tenure's first write and of its driver. The
/// read of the retirement marker removes one that names no store, as each draw of the soak's store does.
///
/// # Errors
///
/// The cut names the first check that fails. It reads unproven where the rig still holds an earlier driver.
fn checked<'a, R, W>(
    rig: &R,
    adapter: &W,
    (plan, local): (&Plan, &FreshRecords<'_>),
) -> Result<(), Cut>
where
    R: CellRig<'a>,
    W: Adapter<'a, R>,
{
    if adapter.unproven(rig) {
        return Err(Cut::unproven("the rig holds an earlier driver"));
    }
    if INLINE_RECOVERY.get() || PARK_RECOVERY.get() {
        return Err(Cut::new("the thread runs a lane or a helper's job itself"));
    }
    adapter.binds(rig, local).map_err(Cut::new)?;
    let held = LocalSource::local(local).map(|record| record.pair());
    if held != Ok(adapter.pair()) {
        return Err(Cut::new(format!("the local record: {held:?}")));
    }
    plan.carried((rig.cap(), &rig.planner()), rig.arena(), adapter.limits())
        .map_err(Cut::new)?;
    let state = local.lock.directory().anchored();
    if condemned_at_draw(&state)? {
        return Err(Cut::new(MARKED));
    }
    let store = std::fs::symlink_metadata(state.join(STORE_DIR)).map(drop);
    match store.map_err(|error| error.kind()) {
        Err(ErrorKind::NotFound) => Ok(()),
        stands => Err(Cut::new(format!(
            "store: the state directory's {STORE_DIR} reads {stands:?}"
        ))),
    }
}

/// Leaves `held` with the rig, and names it as what may still reach the arena.
fn kept<'a, R: CellRig<'a>, T>(rig: &RefCell<&mut R>, held: T, what: &str) -> Result<(), Cut> {
    rig.borrow_mut().contain(held);
    Err(Cut::unproven(what))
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
/// behind the driver's stop. A refused lane or capture policy ends it at its first turn as an [`Exit::Fault`], and a
/// bound of the plan's layout that the duties stand at ends it as one too, so a tenure that ran its passes to its stop
/// is one that returns [`Exit::Stopped`]. The store is the soak's file store, which this call makes under the state
/// directory that `local`'s lock holds, and the lane thread can own its client. No client reaches the owner: the tenure
/// drops the peer's end of its link.
///
/// `stop` is read from the first serving turn on. One that is set while the tenure opens waits for that turn, or for the
/// refusal that ends the open. Cutting the open short on it could leave its volume with the rig.
///
/// Each serving turn calls `watch` behind the duties' turn, on this thread. `watch` does bounded work and never waits,
/// as [`serve`](crate::host::serve) asks of its hook: the owner takes no turn and reads no stop meanwhile.
///
/// # Errors
///
/// The cut names the refused step. The tenure makes no second try and no cold fallback, and a refused recovery or
/// bring-up ends it with the cause in the cut. The cut reads unproven where the driver's stop failed, or where what the
/// step held stays with the rig: an outstanding command table, or the volume or the owner of a refused bring-up. A
/// tenure that fails behind the store's open leaves that store, and another try takes a state directory with none.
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
    checked(rig, adapter, (plan, &local))?;
    let limits = adapter.limits();
    let (bounds, periods) = timed(limits)?;
    let (arena, planner) = (rig.arena(), rig.planner());
    let responses = arena.config().pool(PoolKind::ReadResponse).count;
    let config = plan.endpoint(responses).map_err(Cut::new)?;
    let storage = plan.storage().map_err(Cut::new)?;
    plan.attachable(&storage, arena, (&planner, limits))
        .map_err(Cut::new)?;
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
    let windows = config.put.puts * config.put.window;
    let packets = owner_tests::packet_arena(windows + config.batch, PACKET_LEN);
    let receive = PacketPool::new(&packets, PoolKind::PacketReceive, config.batch)
        .map_err(|error| Cut::new(format!("packets: {error:?}")))?;
    let entries = owner_tests::entries();
    let principals = &owner_tests::PRINCIPALS[..1];

    let rig = RefCell::new(rig);
    let turns = Turns {
        rig: &rig,
        platform: &storage.platform,
        last: Cell::new(0),
        opened: Cell::new(None),
    };
    let (_, transport, _) = crate::net::link::network(64, 8384, 21, [Default::default(); 2]);
    let bound = local.binding.clone();
    let barred = Cell::new(None);
    let connect = || {
        let pair = adapter.pair();
        let held =
            LocalSource::local(lock).map(|record| (record.pair(), record.binding() == &bound));
        let driver = match held == Ok((pair, true)) {
            true => rig.borrow_mut().driver().map_err(Cut::from),
            false => Err(Cut::new(format!("the local record: {held:?}"))),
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
    let started = turns.own()?;
    turns.opened.set(Some(started));
    let reached = seed(&mut client, (shard, &holder, namespace), plan.layout)?;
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
    // A driver whose stop fails may still reach the arena.
    let stopped = |disk: W::Disk| {
        let stopped = rig.borrow_mut().stop_driver(adapter.unwrap(disk));
        stopped.map_err(|cut| Cut::unproven(cut.what))
    };
    let tenure = match recovered {
        Recovery::Tenure(tenure) => tenure,
        Recovery::Waits => return Err(Cut::new("recover: the fresh role waits")),
        Recovery::Ended(ended) => {
            let what = format!("recover: {:?} {:?}", ended.exit, ended.refusal);
            let released = match ended.device {
                Release::Driver(disk) => stopped(disk),
                Release::Outstanding(table) => kept(&rig, table, "the fencer's table"),
                Release::Unconnected => Ok(()),
            };
            let cut = Cut::new(what).behind(released);
            // A connect that this tenure or its rig refused says so, and whether the rig proved the stop behind it.
            return Err(match barred.take() {
                Some(barred) => Cut {
                    what: format!("{}; connect: {}", cut.what, barred.what),
                    unproven: cut.unproven || barred.unproven,
                },
                None => cut,
            });
        }
    };

    let handed = StatusCell::default();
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
            if turns.late(now) {
                storage.withdraw();
            }
            now
        },
        host_form::handover((holder, shard, run), (&handed, &mut unwritten), status),
    );
    let owner = match brought {
        Ok(owner) => owner,
        Err(unbrought) => {
            // The exit of a refused setup step or attach is a fault that holds the refusal's text.
            let what = format!("bring-up: {:?}", unbrought.exit);
            let released = match unbrought.custody {
                Custody::Driver { disk, .. } => stopped(disk),
                Custody::Volume { volume, .. } => kept(&rig, volume, "the volume"),
                Custody::Owner(owner) => {
                    let what = format!("the owner, {:?}", owner.open_reason());
                    kept(&rig, owner, &what)
                }
            };
            return Err(Cut::new(what).behind(released));
        }
    };

    let session = owner.tenure().get();
    std::thread::scope(|threads| {
        // An unwind of the setup is a refused setup: the owner ends through `serve`, and its driver stops.
        let setup = contain(|| {
            let lane = host_form::lane(&gate, threads, client, &storage, storage.recovery.cpus)
                .map_err(|error| format!("lane: {error:?}"))?;
            let now = turns.own().map_err(|cut| cut.what)?;
            capturing(&gate, lane, (holder, periods), (plan, now))
        });
        let mut duties = setup.unwrap_or_else(|_| Err("the duties' setup unwound".to_owned()));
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
                let spent = || Exit::Fault("the duties stand at a bound of the plan".to_owned());
                exit.or_else(|| duties.roll_due().then(spent))
            },
            &mut std::io::sink(),
            PATIENCE_US,
        );
        // The driver stops ahead of the lane's end, which waits for the running job and joins the thread.
        let ended = match served {
            Served::Ended { exit, shutdown } => stopped(shutdown.disk).map(|()| exit),
            Served::Kept { ending, kept: held } => {
                let what = format!("shutdown: {ending:?} {:?}", held.1);
                kept(&rig, held, &what).map(|()| ending)
            }
        };
        match contain(|| drop(duties.map(Duties::end))) {
            Ok(()) => ended,
            Err(_) => {
                let what = format!("the lane's end unwound behind {:?}", ended.as_ref().ok());
                Err(Cut::new(what).behind(ended.map(drop)))
            }
        }
    })
}
