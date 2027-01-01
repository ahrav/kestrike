//! One tenure of a cache owner built by hand from the product's parts, over a rig of the cell.
//!
//! Invariants:
//!
//! - DUTIES-OWN-PASS: the tenure hands the duties a capture policy and turns them. It starts, steps and publishes no
//!   pass, so a checkpoint of the tenure's session that the owner's report names comes from a Publish that the
//!   duties' own pass submitted to the lane.
//! - LANE-APART: the lane takes the store's client that the tenure opened before the first serving turn, on a thread of
//!   its own, and the recovery helpers that encode a cut run on theirs. The tenure refuses a thread that sets
//!   `INLINE_RECOVERY` or `PARK_RECOVERY`, which would run either on the owner's thread. It reads both flags ahead of its
//!   first write, ahead of the lane's start and ahead of each duties' turn. In a test build the owner can still wait for a
//!   running job of the capture pool, an encode or the discard of a pass's leftovers: a poll of a pool started under
//!   the default `helpers::WAIT` waits for that job's end, for up to 60 seconds a poll. While it waits, the owner
//!   serves no request, adopts no view and reads no stop. A span timed on this tenure therefore holds a wait that the
//!   shipped poll lacks, and this module holds no timed span.
//! - CHECKED-AHEAD: the thread, the rig and the records are held to what the tenure asks of them before it writes a
//!   record or starts a driver: no earlier driver left with the rig, the rig's device bound to the records' volume, the
//!   adapter's pair in the host-local record, under the key of the attach that the seed writes, a cap, a command table,
//!   a storage poll and an arena that carry the plan, with the buffers free that the open takes, an attach that a dry run
//!   takes, a clock that reads, and no entry at the store's name in the state directory.
//! - SEED-ONCE: the tenure makes the store's directory itself, by a create that asks mode 0700 and refuses a taken
//!   name, directly ahead of the open of the store's client, and it refuses a state directory that holds an entry at the
//!   store's name, whatever the entry holds. The module does these two things for a fresh store and no more. That open
//!   then creates the watermark log, and the seed behind it the coverage page, the shard and the volume record. For
//!   each of the four, the store's look for an absent name and its publication are two steps. In the start commit's
//!   tree the publication is a rename that replaces what stands at the name, and the create then reports success.
//!   There a writer outside the store's locks that enters the directory between the tenure's create and the last of
//!   the four can put a log or a record at its name between the look and the rename, and the rename replaces it. In
//!   this tree the publication refuses a taken name, so what took the name stands and the create returns a refusal. On
//!   both trees the tenure's create does not make the directory known to be empty at the open, and a tenure starts
//!   fresh and opens cold only where no such writer came. A second store client of this process over the same directory
//!   is admitted: no lock of the file store refuses it, and in the start commit's tree its open can write an older
//!   watermark over a newer one. Keeping one from the tenure's store directory while the tenure lives is the duty of
//!   whoever holds the tenure's lock value, the `watch` hook of a case and its threads among them: that hook runs on
//!   the tenure's thread while the tenure lives. The duty runs from the tenure's call until the lane, where one
//!   started, has joined and the tenure's store client is dropped, behind a refused step and behind a cut that reads
//!   unproven as well. No code holds that duty. The owner lock of the state directory, which the caller holds, keeps
//!   out the processes that take it. Behind its create the module holds off no process that does not take it: such a
//!   process can replace the directory, or put a log or a record in it that the open takes for the store's own.
//! - PAIR-BEFORE-CONNECT: the connect starts the rig's driver only where the host-local record, read again there, holds
//!   the pair that the adapter's driver issues as and the binding of the tenure's records.
//! - PASS-OR-FAULT: a tenure whose duties stand at a bound of the plan's layout, its checkpoint slots spent among them,
//!   or whose duties' open has stopped, or whose owner has withdrawn, ends as a fault. Without that it would serve on
//!   with no pass and stop clean. An exit that the owner names in the same turn comes ahead of the fault. A withdrawn
//!   owner that would name one at a later turn ends here, with the withdrawal's cause in the fault.
//! - CONTAINED-OR-STOPPED: a tenure returns behind the stop of its driver, also where a refused step hands the driver
//!   back with no command under way. A driver or a command table that may still reach the arena stays with the rig
//!   (`CellRig::contain`). The cut reads unproven wherever no stop is proven: there, behind a stop that failed, behind a
//!   start that the rig did not settle, and behind a step that unwound with the driver in its hands. Behind the last
//!   three the tenure has nothing of the driver in hand, and it calls `contain` all the same, so a rig that counts those
//!   calls refuses the next tenure over it. Where the rig's own refusal of a start reads unproven, the cut takes that
//!   word and the rig keeps the record. The caller of a tenure whose cut reads unproven keeps the arena mapped.
//! - CHECKS-ENDED: no thread that the owner checked bodies on outlives the tenure, also where the owner stays with the
//!   rig. A kept owner that has a job out with such a thread is turned at the tenure's last reading until it took the job
//!   back, a bounded count of turns, and a cut whose owner still has one out then says that the threads run on.
//!
//! The tenure starts its driver by `CellRig::driver`, the one start that both trees the module is built in hold. Over
//! a bound volume that start reads the canary ahead of the fence, so a volume that another pair holds reserved
//! refuses the tenure at its connect.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::num::NonZeroU16;
use std::os::unix::fs::DirBuilderExt;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;

use super::super::cell::owner::{CellRig, Cut, MARKED, condemned_at_draw};
use super::super::gated::owner::{BOUNDS, DEADLINE_FLOOR_US, WINDOW_US, boot_ticks};
use super::super::gated::sizing::INTERVALS;
use super::client::{Memory, TapeClient};
use super::host_form;
use super::sizing::{Journal, Plan};
use crate::bind::{FreshRecords, OwnerLock};
use crate::failover::attachments::InstanceId;
use crate::failover::bounds::Bounds;
use crate::failover::evidence::Pair;
use crate::failover::fresh::Refusals;
use crate::failover::poll::Holder;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{
    Ancestry, AttachmentEvent, CreationSource, ERA, EXECUTION, EventKind, Execution, Layout,
    Lineage, NamedCheckpoint, Namespace, Reach, ShardRecord, VolumeId, VolumeRecord, VolumeState,
    attachment_key,
};
use crate::failover::report::{Captures, RecoveryStatus};
use crate::failover::restart::LocalSource;
use crate::failover::serving::State;
use crate::host::duties::{Open, Periods, Records};
use crate::host::fencer::Fencer;
use crate::host::link::StatusCell;
use crate::host::recover::{Reached, Recovery, Role, Sources};
use crate::host::serve::{Custody, Served};
use crate::host::{Duties, Exit, HostGate, Inputs, Lane};
use crate::net::ownership::{Shard, ShardGeneration};
use crate::net::{Datagrams, Keys, MAX_DATAGRAM, Owner, PacketPool, owner_tests};
use crate::soak::STORE_DIR;
use crate::storage::checkpoint::SuffixBounds;
use crate::storage::device::spdk::connect::ConnectError;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::page_coverage::page_len;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::store::{Client, Key, Store, WatermarkLog};
use crate::storage::{
    BootClock, Disk, EngineBudget, INLINE_RECOVERY, PARK_RECOVERY, PoolKind, ReservationLimits,
    ServingClock, SpdkAttachError, Storage, contain,
};

const REPORT_PERIOD_US: u64 = 100_000;
/// The record view's period and, by the default of [`Periods::new`], the suffix step's. The log refuses a record that
/// would pass its reserved end, or the certified end by more than the 64 blocks of [`BOUNDS`], and a step alone moves
/// those ends. Where each step is on time and moves the certified end by all 64 blocks, the journal takes 1,280 blocks a
/// second. That is a sustained rate and no bound of one second: a step that is due behind a certificate, or that leaves
/// the reserved end where it stands, admits fewer, and room left from before admits more. Fills that share a block count
/// once.
const VIEW_US: u64 = 50_000;
/// The duties list no attachments here; the period and its deadline fill `Periods`.
const LISTING_US: u64 = 1_000_000;
const LISTING_DEADLINE_US: u64 = 5_000;
const STORE_DEADLINE_US: u64 = 5_000;
/// The bound of the open, from the recovery's start behind the seed to a `Live` owner, and the bound of the teardown's
/// drain. Each is held at a reading of the turn clock: the fencer's, one ahead of each poll of the bring-up, and the
/// tenure's own behind it. It interrupts no connect, no store request and no poll, which can each pass it.
const PATIENCE_US: u64 = 10_000_000;
/// The number of the seed's one attach event, whose reservation key the host-local record holds.
const ATTACH: u32 = 0;

thread_local! {
    /// The source of this thread's turn clock, in nanoseconds. A case can put its own in the place of the boot clock.
    pub(super) static TICKS: Cell<fn() -> Option<u64>> = const { Cell::new(boot_ticks) };
    /// The count of the tenure's [`Turns::own`] readings on this thread, the one under way among them.
    pub(super) static OWN: Cell<u32> = const { Cell::new(0) };
    /// What the drain at the end of this thread's last tenure left in its link: the references to the owner's buffers, and the
    /// datagrams that stood in either direction, copies with no such reference among them. It reads `None` from a tenure's
    /// first line until that drain has run, so a reading of nothing left is one that the drain of this tenure wrote. No other
    /// file of the module sets it: a case reads it by [`linked`].
    static LINKED: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
}

/// What the drain at the end of this thread's last tenure left in its link, and `None` where that tenure ended ahead of it.
pub(super) fn linked() -> Option<(usize, usize)> {
    LINKED.get()
}

/// What the owner takes of a rig's driver: the driver as the fencer connects it, the pair it issues reservation
/// commands as, and its limits. It also answers for the rig ahead of the driver. The pair and the limits, and the rig's
/// arena and planner, are one value for the life of each: the tenure's checks rest on that, and it reads them again
/// behind its checks.
pub(super) trait Adapter<'a, R: CellRig<'a>> {
    type Disk: Disk;

    /// Both timeouts are microseconds of the turn clock.
    fn limits(&self) -> ReservationLimits;

    fn pair(&self) -> Pair;

    /// Whether `rig` holds a driver, or a start of one, whose stop is unproven: an earlier tenure's ahead of this one's
    /// checks, or this one's own behind a connect that gave it no driver.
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

/// What a serving turn shows its watch, in each of its two calls. The first follows the owner's poll, ahead of the
/// duties' turn, so a client that is turned in it reads what the owner has just sent. The second follows the duties' turn,
/// so a client that is turned in it sends what fell due meanwhile ahead of the owner's next poll. A serving turn is the
/// unit that is counted, with both calls of the watch inside it.
pub(super) struct Turn<'t, 'l> {
    /// The tenure's session.
    pub(super) session: u64,
    /// Whether the duties' turn of this serving turn has run: false in the first call and true in the second. A watch that
    /// reads the duties' state, the captures, the checkpoint and what it owes them, reads it where this is true.
    pub(super) behind: bool,
    /// The duties' counts of refused and abandoned captures.
    pub(super) captures: Captures,
    /// The bounds of the journal that the tenure handed its duties.
    pub(super) handed: Journal,
    /// Set by a watch, in the second call, that asks the duties for a pass over a tenure that changed nothing
    /// ([`host_form::owe`]).
    pub(super) owed: &'t Cell<bool>,
    /// The one client of the owner's endpoint, over its end of the owner's link. It sends and receives nothing but where
    /// the watch turns it, so on the owner's thread. A client that no watch turns asks for no session.
    pub(super) client: &'t RefCell<TapeClient<'l>>,
    named: &'t dyn Fn() -> Option<NamedCheckpoint>,
    room: &'t dyn Fn() -> Option<usize>,
    checks: &'t dyn Fn() -> Option<usize>,
    journal: &'t dyn Fn() -> Option<(u64, u64)>,
    stray: &'t dyn Fn(),
}

impl Turn<'_, '_> {
    /// The checkpoint in the owner's report entry, which the last record view read. Each call builds an entry.
    pub(super) fn checkpoint(&self) -> Option<NamedCheckpoint> {
        (self.named)()
    }

    /// The payload writes that the owner's volume has room for at this reading: over an idle volume the bound on them that
    /// the tenure set, and none on a tree whose owner gives no such reading. A write of the journal or of a checkpoint is
    /// none of them.
    pub(super) fn write_room(&self) -> Option<usize> {
        (self.room)()
    }

    /// The threads beside the owner's own that the owner checks bodies on, and none on a tree whose owner has no such thread.
    pub(super) fn check_threads(&self) -> Option<usize> {
        (self.checks)()
    }

    /// What the tenure's own log stands open under, read from the log as [`journal`] says. The first figure is of the kind of
    /// `gathers_ns` of [`handed`](Self::handed), and the second of `queue`.
    pub(super) fn journal(&self) -> Option<(u64, u64)> {
        (self.journal)()
    }

    /// Ends the tenure's second use of its journal blocks and checkpoint slots, as a write of its metadata area
    /// that ends otherwise than written does.
    pub(super) fn stray(&self) {
        (self.stray)();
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
    /// Whether the last reading failed.
    unread: Cell<bool>,
}

impl<'a, R: CellRig<'a>> Turns<'_, '_, R> {
    /// `None` where the boot clock does not read.
    fn read(&self) -> Option<u64> {
        self.rig.borrow_mut().service();
        let ticks = TICKS.get()();
        self.unread.set(ticks.is_none());
        let ticks = ticks?;
        self.platform.ticks(&[Some(ticks)]);
        self.last.set(self.last.get().max(ticks / 1_000));
        Some(self.last.get())
    }

    /// A reading for the bring-up and the serving loop, which each read their clock inside an unwind boundary.
    fn now(&self) -> u64 {
        self.read().expect("the boot clock reads")
    }

    /// A reading that the tenure takes outside those boundaries: one ahead of the store, which checks the clock alone,
    /// one behind the seed, which the open's bound and the recovery count from, and one behind the bring-up, which the
    /// capture policy counts from.
    fn own(&self) -> Result<u64, Cut> {
        OWN.set(OWN.get() + 1);
        (self.read()).ok_or_else(|| Cut::new("the boot clock does not read"))
    }

    /// Whether `now` is past the open's bound.
    fn late(&self, now: u64) -> bool {
        (self.opened.get()).is_some_and(|opened| now - opened > PATIENCE_US)
    }

    /// `what`, the end of a step of the open, with the tenure's own cause where its clock or its bound ended the step.
    fn ended(&self, what: String) -> String {
        match (self.unread.get(), self.late(self.last.get())) {
            (true, _) => format!("{what}, the boot clock does not read"),
            (false, true) => format!("{what}, past the open's bound"),
            (false, false) => what,
        }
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
/// The cut names the refusal of either, a preempt timeout past the authority's window, or a timeout of a reservation
/// command under the gated owner's floor, which a turn of the owner could outlast.
pub(super) fn timed(limits: ReservationLimits) -> Result<(Bounds, Periods), Cut> {
    let (report, preempt) = (limits.report_timeout(), limits.preempt_timeout());
    if preempt > WINDOW_US {
        let why = format!("limits: a preempt timeout of {preempt} us passes the window");
        return Err(Cut::new(why));
    }
    if report.min(preempt) < DEADLINE_FLOOR_US {
        let why = format!("limits: timeouts of {report} and {preempt} us fall below the floor");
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

/// What the journal log of `storage` stands open under, as far as the log itself gives it back: the nanoseconds of the
/// setting by which it seals an open block, and then the blocks that it lets be not durable. The first is no reading of how
/// long a block gathered records: a call that asks it seals one sooner, and the log's pace can hold one longer. The answer
/// is `None` ahead of the log's opening, and where another thread holds the log at this reading.
pub(super) fn journal(storage: &Storage<TestPlatform>) -> Option<(u64, u64)> {
    let read = storage.with_suffix(|log| Some((log.flush_ns(), log.backlog(|| None)?.limit)));
    read.ok().flatten()
}

/// The duties of a serving tenure of `plan` over `lane`, with the plan's capture policy counted from `now_us` and under the
/// bounds `handed` of the journal.
///
/// # Errors
///
/// The text names the refusal of the policy, or of the duties to run captures under it.
pub(super) fn capturing<'l, S: Store, L: WatermarkLog>(
    gate: &HostGate,
    lane: Lane<'l, S, L, TestPlatform>,
    (holder, periods): (Holder, Periods),
    (plan, now_us): (&Plan, u64),
    handed: SuffixBounds,
) -> Result<Duties<'l, S, L, TestPlatform>, String> {
    let policy = plan.policy(now_us)?;
    let records = Records {
        holder,
        instance: &|_| None,
    };
    let gates = (gate, StandbyGate::qualified());
    Duties::new(gates, lane, records, None, handed, periods)
        .capturing(policy, EngineBudget::unlimited())
        .map_err(|refused| format!("capturing: {:?}", refused.cause))
}

/// Refuses a thread whose flags would run the lane or a helper's job on it. Each is read where a lane or a helpers' pool
/// starts, so a flag that changes behind one check is caught by the next.
fn threaded() -> Result<(), String> {
    match INLINE_RECOVERY.get() || PARK_RECOVERY.get() {
        true => Err("the thread runs a lane or a helper's job itself".to_owned()),
        false => Ok(()),
    }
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
    threaded().map_err(Cut::new)?;
    adapter.binds(rig, local).map_err(Cut::new)?;
    let pair = adapter.pair();
    let held = LocalSource::local(local).map(|record| record.pair());
    if held != Ok(pair) {
        return Err(Cut::new(format!("the local record: {held:?}")));
    }
    if attachment_key(ATTACH) != Some(pair.key) {
        let why = format!("the local record: {pair:?} under another key than the seed's attach");
        return Err(Cut::new(why));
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

/// Makes the store's directory in the locked state directory by a create that refuses a taken name, so no store that
/// came to the name behind the look of [`checked`] is adopted by the open behind it. That open does not ask that a
/// directory which it finds at the name is empty and adopts a filled one as it stands, and a process that takes no lock
/// can still replace the directory, or write into it, ahead of the open.
fn made(lock: &OwnerLock) -> Result<(), Cut> {
    let store = lock.directory().anchored().join(STORE_DIR);
    let made = std::fs::DirBuilder::new().mode(0o700).create(store);
    made.map_err(|error| {
        let kind = error.kind();
        Cut::new(format!(
            "store: the state directory's {STORE_DIR} is not made: {kind:?}"
        ))
    })
}

/// Leaves `held` with the rig, and names it as what may still reach the arena.
fn kept<'a, R: CellRig<'a>, T>(rig: &RefCell<&mut R>, held: T, what: &str) -> Cut {
    rig.borrow_mut().contain(held);
    Cut::unproven(what)
}

/// The turns that a kept owner is given to take back what its checks have out, and the wait ahead of each of them.
const VERDICT_TURNS: u32 = 200;
const VERDICT_WAIT: std::time::Duration = std::time::Duration::from_millis(1);

/// [`kept`] for an owner. The threads that it checks bodies on are no part of what stays: each turns on its CPU until its
/// owner ends it, which a kept owner does no more. So they end here. The owner refuses that while a check has a job out,
/// whether the thread is done with it or not, and a turn of the owner alone takes a job back. Nobody turns a kept owner
/// again, so the tenure turns it here, at `last`, its last reading of the turn clock and no later one, for a bounded count
/// of turns with a bounded wait ahead of each, until the threads end. A cut whose owner still has a job out behind them
/// says that the threads run on. Nothing of the owner's driver, its commands or their buffers is given up for it.
fn kept_owner<'a, 'r, R, D, T>(
    rig: &RefCell<&mut R>,
    mut owner: Owner<'_, 'r, '_, TestPlatform, D, T>,
    (what, last): (String, u64),
) -> Cut
where
    R: CellRig<'a>,
    D: Disk,
    T: Datagrams<'r>,
{
    let ended = contain(|| {
        let mut ended = host_form::end_checks(&mut owner);
        for _ in 0..VERDICT_TURNS {
            if ended.is_ok() {
                break;
            }
            std::thread::sleep(VERDICT_WAIT);
            owner.poll(last);
            ended = host_form::end_checks(&mut owner);
        }
        ended
    });
    let what = match ended.unwrap_or_else(|_| Err("their end unwound".to_owned())) {
        Ok(()) => what,
        Err(why) => format!("{what}; the threads of its checks run on: {why}"),
    };
    kept(rig, owner, &what)
}

/// Creates the shard and the volume record of a tenure's start, each by the file store's create, and returns the reach
/// the shard record states. The tenure acknowledges no invalidation, so it writes no coverage entry, and one page
/// suffices for any population: each page more is one more fence write at the open. The page's cap takes the intervals
/// of one key.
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
            seq: ATTACH,
            kind: EventKind::Attach,
            host: holder.host,
            era: ERA,
            instance: Some(holder.instance),
        }],
        shard: Some(shard),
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
/// bound of the plan's layout that the duties stand at, an open of theirs that stopped, or a withdrawal of the owner
/// that names no exit ends it as one too, so a tenure that ran its passes to its stop is one that returns
/// [`Exit::Stopped`]. The store is the soak's file store, which this call makes under the state directory that `local`'s
/// lock holds, and the lane thread can own the store's client. The owner's endpoint admits one wire client, which the
/// tenure makes over the owner's link and each turn shows `watch` ([`Turn::client`]). Where no watch turns it, no request
/// reaches the owner. Behind the last serving turn nothing turns it either: what the owner sent it and it has not
/// received is dropped there, with the references to the owner's buffers, so the teardown's drain waits for none of it.
///
/// `stop` is read behind each serving turn, and a set-up that failed ends the tenure at the first one whatever `stop`
/// reads. One that is set while the tenure opens waits for that turn, or for the refusal that ends the open. Cutting the
/// open short on it could leave its volume with the rig.
///
/// `watch` runs twice in each serving turn, on this thread: behind the owner's poll and behind the duties' turn
/// ([`Turn::behind`]). A tenure whose set-up failed ends with no call of it. The flags of a thread that came to run a lane
/// or a helper's job itself are read ahead of the first call and ahead of the duties' turn, and the tenure ends at that
/// reading with no further call. `watch` does bounded work and never waits, as [`serve`](crate::host::serve()) asks of its
/// hook: the owner takes no turn and reads no stop meanwhile.
///
/// # Errors
///
/// The cut names the refused step. The tenure makes no second try and no cold fallback, and a refused recovery or
/// bring-up ends it with the cause in the cut. The cut reads unproven where the rig holds an earlier driver, where the
/// rig's start of the driver reads so or did not settle, where the driver's stop failed, where a step unwound with the
/// driver in its hands, or where what the step held stays with the rig: an outstanding command table, the volume or the
/// owner of a refused bring-up, or the owner of a teardown that did not drain. The store's directory can stand from its
/// create on, so a tenure that fails there or behind it can leave an entry at the store's name, which refuses the next
/// try over that state directory.
pub(super) fn tenure<'a, R, W>(
    rig: &mut R,
    adapter: &W,
    (plan, mut local): (&Plan, FreshRecords<'_>),
    stop: &AtomicBool,
    watch: &mut dyn FnMut(&Turn<'_, '_>),
) -> Result<Exit, Cut>
where
    R: CellRig<'a>,
    W: Adapter<'a, R>,
{
    let gate = HostGate::qualified();
    LINKED.set(None);
    checked(rig, adapter, (plan, &local))?;
    let limits = adapter.limits();
    let (bounds, periods) = timed(limits)?;
    // The one value that the duties take and that each turn shows. No plan gives it: it is the gated owner's of the tree that
    // the module is built in.
    let suffix = BOUNDS;
    let (arena, planner) = (rig.arena(), rig.planner());
    // The claim comes ahead of the tenure's storage and of the store, and the view is read once it is the tenure's own: a
    // packet that another holder took behind the check of the arena is found here, where the refusal leaves no record. From
    // the claim on, the endpoint alone leases from the view.
    let receive = PacketPool::new(arena, PoolKind::PacketReceive, plan.host().reserve)
        .map_err(|error| Cut::new(format!("packets: {error:?}")))?;
    match receive.not_free() {
        0 => {}
        1 => {
            let why = "packets: 1 of the pool's packets is lent at the claim of its view";
            return Err(Cut::new(why));
        }
        lent => {
            let why =
                format!("packets: {lent} of the pool's packets are lent at the claim of its view");
            return Err(Cut::new(why));
        }
    }
    let config = plan.endpoint();
    let storage = plan.storage().map_err(Cut::new)?;
    plan.attachable(&storage, arena, (&planner, limits))
        .map_err(Cut::new)?;
    let lock = local.lock;
    let volume = VolumeId::new(&local.binding.volume).ok_or_else(|| Cut::new("binding: volume"))?;
    let instance =
        InstanceId::new(&local.binding.instance).ok_or_else(|| Cut::new("binding: instance"))?;
    let entries = owner_tests::entries();
    let principals = &owner_tests::PRINCIPALS[..1];
    let memory = Memory::new(plan)?;
    let pool = memory.pool()?;

    let rig = RefCell::new(rig);
    let turns = Turns {
        rig: &rig,
        platform: &storage.platform,
        last: Cell::new(0),
        opened: Cell::new(None),
        unread: Cell::new(false),
    };
    let links = [Default::default(); 2];
    let (near, transport, net) = crate::net::link::network(64, MAX_DATAGRAM, 21, links);
    let link = Rc::clone(&net);
    let wire = RefCell::new(TapeClient::new((&memory, &pool), (near, net))?);
    OWN.set(0);
    turns.own()?;
    made(lock)?;
    let (mut client, (shard, host, namespace)) =
        crate::soak::gated_client(lock).map_err(Cut::new)?;
    let holder = Holder {
        volume,
        host,
        instance,
    };
    let inputs = Inputs::new(shard, holder, bounds, limits, INTERVALS)
        .ok_or_else(|| Cut::new("limits: they disagree with the bounds"))?;
    let bound = local.binding.clone();
    let barred = Cell::new(None);
    // Set from the call of the rig's start to its answer, so a start that unwinds leaves it set.
    let starting = Cell::new(false);
    let connect = || {
        let pair = adapter.pair();
        let held =
            LocalSource::local(lock).map(|record| (record.pair(), record.binding() == &bound));
        let driver = match held == Ok((pair, true)) {
            true => {
                starting.set(true);
                let started = rig.borrow_mut().driver();
                let started = started.map(|disk| adapter.wrap(disk));
                starting.set(false);
                started.map_err(Cut::from)
            }
            false => Err(Cut::new(format!("the local record: {held:?}"))),
        };
        match driver {
            Ok(disk) => Ok((disk, pair)),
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
    let reached = seed(&mut client, (shard, &holder, namespace), plan.layout())?;
    let started = turns.own()?;
    turns.opened.set(Some(started));
    let recovered = crate::host::recover(
        host_form::gated(&gate),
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
    // A driver whose stop fails or unwinds may still reach the arena.
    let stopped = |disk: W::Disk| {
        let stopped = contain(|| rig.borrow_mut().stop_driver(adapter.unwrap(disk)));
        let stopped = stopped.unwrap_or_else(|_| Err(Cut::new("the rig's stop unwound")));
        stopped.map_err(|cut| kept(&rig, (), &cut.what))
    };
    let tenure = match recovered {
        Recovery::Tenure(tenure) => tenure,
        Recovery::Waits => return Err(Cut::new("recover: the fresh role waits")),
        Recovery::Ended(ended) => {
            let what = turns.ended(format!("recover: {:?} {:?}", ended.exit, ended.refusal));
            let unsettled = starting.get() || adapter.unproven(&**rig.borrow());
            let released = match host_form::released(ended.device) {
                Some(Ok(disk)) => stopped(disk),
                Some(Err(table)) => Err(kept(&rig, table, "the fencer's table")),
                None if unsettled => {
                    Err(kept(&rig, (), "the rig did not settle its driver's start"))
                }
                None => Ok(()),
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
    let mut budget = EngineBudget::new(planner.budget);
    let hand_over = host_form::handover((holder, shard, run), (&handed, &mut unwritten), status);
    let bring_up = || {
        let brought = crate::host::bring_up(
            host_form::gated(&gate),
            *tenure,
            host_form::attachment(
                &storage,
                ScriptedClock::trusted(),
                planner.table_depth,
                planner.tick,
            ),
            host_form::endpoint(
                (
                    config,
                    Keys {
                        principals,
                        entries: &entries[..1],
                        epoch: 1,
                        put: principals,
                    },
                ),
                &plan.host().checks,
                transport,
                &receive,
            ),
            &mut budget,
            None,
            || {
                let now = turns.now();
                // The withdrawal ends a bring-up that would wait for a device without end.
                if turns.late(now) {
                    storage.withdraw();
                }
                now
            },
            hand_over,
        );
        // A serving start sets this bound between its attach and its owner's start. Here it follows both, inside the boundary
        // that holds them, so an unwind of it ends as one of the bring-up does. No fill comes ahead of it: the client sends
        // nothing until a serving turn shows it to the watch. It holds the payload writes, and a write of the journal or of a
        // checkpoint stands beside them.
        brought.map(|mut owner| {
            host_form::bound_writes(&mut owner, plan.host().open_writes);
            owner
        })
    };
    // The attach takes the driver, and an unwind of it leaves by this call with the driver dropped.
    let brought = contain(bring_up).map_err(|_| kept(&rig, (), "the bring-up unwound"))?;
    let owner = match brought {
        Ok(owner) => owner,
        Err(unbrought) => {
            // The exit of a refused setup step or attach is a fault that holds the refusal's text.
            let what = turns.ended(format!("bring-up: {:?}", unbrought.exit));
            let released = match unbrought.custody {
                Custody::Driver { disk, .. } => stopped(disk),
                Custody::Volume { volume, .. } => Err(kept(&rig, volume, "the volume")),
                Custody::Owner(owner) => {
                    let what = format!("the owner, {:?}", owner.open_reason());
                    Err(kept_owner(&rig, *owner, (what, turns.last.get())))
                }
            };
            return Err(Cut::new(what).behind(released));
        }
    };

    let session = owner.tenure().get();
    std::thread::scope(|threads| {
        // An unwind of the setup is a refused setup: the owner ends through `serve`, and its driver stops.
        let setup = contain(|| {
            let now = turns.own().map_err(|cut| cut.what)?;
            // The bring-up reads its clock ahead of each poll, so its last poll can come live past the bound.
            if turns.late(now) {
                return Err("the owner came live past the open's bound".to_owned());
            }
            threaded()?;
            let lane = host_form::lane(&gate, threads, client, &storage, storage.recovery.cpus)
                .map_err(|error| format!("lane: {error:?}"))?;
            capturing(&gate, lane, (holder, periods), (plan, now), suffix)
        });
        let mut duties = setup.unwrap_or_else(|_| Err("the duties' setup unwound".to_owned()));
        // Set by the hook of each serving turn and cleared by each reading of the loop's clock, so a reading that finds it
        // clear stands behind the last turn, where nothing takes the client's datagrams out of the link any more. The
        // teardown's second reading is the first such one, and its drain waits for what the link gives back there.
        let turned = Cell::new(true);
        // The owner's last release runs outside the loop's own unwind boundary, with the driver in its hands.
        let served = contain(|| {
            crate::host::serve(
                &gate,
                owner,
                stop,
                || {
                    if !turned.replace(false) {
                        let mut link = link.borrow_mut();
                        link.kill(0);
                        link.release_tx();
                    }
                    turns.now()
                },
                |owner, now| {
                    turned.set(true);
                    let duties = match &mut duties {
                        Ok(duties) => duties,
                        Err(why) => return Some(Exit::Fault(why.clone())),
                    };
                    let mut exit = None;
                    for behind in [false, true] {
                        // The first call of the watch can set a flag, so both are read again ahead of the duties' turn.
                        if let Err(why) = threaded() {
                            return Some(Exit::Fault(why));
                        }
                        if behind {
                            exit = duties.turn(owner, now);
                        }
                        let owed = Cell::new(false);
                        watch(&Turn {
                            session,
                            behind,
                            captures: duties.captures(),
                            handed: Journal::of(suffix, "fixture"),
                            owed: &owed,
                            client: &wire,
                            named: &|| owner.report_entry(now, &duties.observed())?.checkpoint,
                            room: &|| host_form::write_room(owner),
                            checks: &|| host_form::check_threads(owner),
                            journal: &|| journal(&storage),
                            stray: &|| host_form::stray(&storage),
                        });
                        if behind && owed.get() {
                            host_form::owe(duties);
                        }
                    }
                    let stands = match (owner.authority_state(), duties.open()) {
                        (State::Withdrawn | State::Closed, _) => {
                            let cause = owner.authority_withdrawal();
                            Some(format!("the owner withdrew, {cause:?}"))
                        }
                        (_, Open::Stopped) => Some("the duties' open stopped".to_owned()),
                        _ => (duties.roll_due())
                            .then(|| "the duties stand at a bound of the plan".to_owned()),
                    };
                    exit.or(stands.map(Exit::Fault))
                },
                &mut std::io::sink(),
                PATIENCE_US,
            )
        });
        // A teardown that lost its clock ahead of that reading has left the link as it was. Neither end takes anything from
        // it behind the loop, so what stands in it goes here, with the references to the owner's buffers.
        let drained = || {
            let mut link = link.borrow_mut();
            link.kill(0);
            link.kill(1);
            link.release_tx();
            LINKED.set(Some((link.nic_held(), link.pending(0) + link.pending(1))));
        };
        drained();
        // The driver stops ahead of the lane's end, which waits for the running job and joins the thread.
        let ended = match served {
            Ok(Served::Ended { exit, shutdown }) => match stopped(shutdown.disk) {
                Ok(()) => Ok(exit),
                failed => Err(Cut::new(format!("serve: {exit:?}")).behind(failed)),
            },
            Ok(Served::Kept { ending, kept: held }) => {
                let (owner, blockers) = *held;
                let what = format!("shutdown: {ending:?} {blockers:?}");
                let cut = kept_owner(&rig, owner, (what, turns.last.get()));
                // The turns that took the checks' jobs back can have sent the client an end, which nobody takes out of the
                // link any more.
                drained();
                Err(cut)
            }
            Err(_) => Err(kept(&rig, (), "the owner's release unwound")),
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
