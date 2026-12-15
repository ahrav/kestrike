//! One incarnation of an owner process, from its `Starting` status to its one exit, as non-test code that takes its
//! gates, clocks, disk, transport and store from its caller. [`begin`], [`settle`] and [`turn`] are the phases a
//! caller that steps its owners on one thread calls; [`incarnate`] is the blocking driver over them, with
//! [`bring_up`] and [`serve`] as its two loops.
//!
//! Invariants:
//!
//! - HOST-GATE: every function here takes its gates as parameters and constructs none.
//! - STARTING-ORDER: [`begin`] publishes a `Starting` status that carries the caller's run before its first store
//!   read and before its sequence can reach a device, and runs no sequence where the cell refused that status.
//! - ONE-EXIT: [`incarnate`] returns one [`Exit`]. An exit that parks holds the process in [`wait`] behind its
//!   parked status and runs no second recovery; the way the park ended comes back beside the exit.
//! - FALLBACK-PAIRED: a bring-up that ends short of `Live` reaches [`settle`], which calls [`fall_back`] exactly
//!   once, inside an unwind boundary, ahead of the hand-over and of the custody's release.
//! - FOUR-BUILDERS: serving duties come from [`Duties::new`] and each of the builders `capturing`, `rolling`,
//!   `requesting` and `linked` whose inputs the caller gave. A refused capture policy ends the tenure before it
//!   serves.
//! - STOP-BEFORE-WAIT: the caller's stop takes the custody an incarnation leaves, the transport beside the disk
//!   side, before the store lane ends and before a park begins, so a stalled store job holds no driver back. A park
//!   follows only a stop that returned `Ok`, or an end that left nothing to stop. An incarnation that took no
//!   custody returns its transport in its result.
//! - CAUSE-KEPT: a refused open's [`Cause`] is the value the refusing step returned.
//!
//! What ends each wait of an incarnation: [`begin`]'s wait for the agent's take polls `now_us` and yields the
//! thread between readings; a sequence's device steps are timed on [`Device::clock`]; the bring-up and the drains
//! of [`settle`] and of a teardown poll `now_us` with no yield; a park waits in the caller's `park` and reads the
//! stop flag; and the lane's end is the lane's own. A caller on one thread passes clocks that advance with their
//! readings or drive the other actors from them.

use std::cell::Cell;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, Ordering};

use super::cause::Cause;
use super::duties::{Duties, Linked, Periods, Records, STATUS_US};
use super::exit::{Exit, Rerun};
use super::fallback::{Fallback, fall_back};
use super::fencer::{Connect, Fencer, Release};
use super::gate::HostGate;
use super::inputs::{self, Inputs};
use super::lane::{Lane, Plane};
use super::link::{Link, Run, Status, StatusCell};
use super::recover::{
    Ended, Reached, Recovery, Role, Sources, Tenure, hand_over, held_status, recover, retried,
    survey,
};
use super::serve::{
    Attachment, Custody, Endpoint, Handover, Served, Teardown, Unbrought, bring_up, serve,
    teardown, wait,
};
use crate::failover::attachments::{ControlPlane, InstanceId};
use crate::failover::fresh::Refusals;
use crate::failover::planned::{Deadline, RequestKey};
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{Execution, Host};
use crate::failover::report::{Phase, RecoveryRefusal, RecoveryStatus};
use crate::failover::single_reach::{HoldRecords, HoldSource};
use crate::net::ownership::{ActivatedEpoch, ShardGeneration};
use crate::net::{Blockers, Datagrams, Owner, Shutdown};
use crate::storage::checkpoint::SuffixBounds;
use crate::storage::store::{Client, Store, WatermarkLog};
use crate::storage::{
    BufferArena, CaptureConfig, CapturePolicy, CommandTable, Disk, EngineBudget, OpenReason,
    Platform, QuiesceProgress, ServingClock, Volume, contain,
};

pub use super::serve::turn;

/// The fault of an incarnation whose `Starting` status the cell refused on every try.
pub const UNANNOUNCED: &str = "incarnation: the status cell refused the Starting status";
/// The fault of an incarnation whose volume read returned another volume's record.
pub const MISREAD: &str = "incarnation: the volume read returned another volume's record";

/// The run an incarnation publishes as, and the link it publishes to.
pub struct Announce<'l> {
    pub link: &'l Link,
    /// The process id and incarnation the supervisor gave this run, which every status of it carries.
    pub run: Run,
    /// The tries of the `Starting` publication and of each hand-over of a final status.
    pub tries: NonZeroU32,
    /// How long [`begin`] waits for the agent to take the `Starting` status before its role read, in microseconds
    /// of its clock, capped at [`STATUS_US`]. Zero reads the clock once and waits for no take.
    pub taken_us: u64,
}

/// What a fencer is built from: the connect its sequence runs at its first device step, the arena its table is
/// built over and the clock its steps are timed on.
pub struct Device<'a, P: Platform, C> {
    pub connect: C,
    pub arena: &'a BufferArena<P>,
    pub clock: &'a dyn ServingClock,
}

/// Where [`begin`] left an incarnation.
pub enum Begun<'a, P: Platform, D: Disk> {
    /// The sequence of `role`, a restart or a fresh first acquisition, acquired its tenure.
    Tenure {
        tenure: Box<Tenure<'a, P, D>>,
        role: Role,
    },
    /// The incarnation ended ahead of a tenure: the `Starting` status went unpublished ([`UNANNOUNCED`]), the
    /// role read failed ([`Rerun::Records`]), or [`recover`] ended.
    Ended(Box<Unbegun<'a, D>>),
    /// The records name this host standby or name it in no role. No sequence ran and no device was touched.
    Waits(Role),
}

/// An incarnation that ended ahead of a tenure.
pub struct Unbegun<'a, D: Disk> {
    pub exit: Exit,
    /// The refused open's cause: the one [`recover`] returned, or else the exit.
    pub cause: Cause,
    /// The class of the sequence's own refusal, as the volume's recovery status took it ([`Ended::refusal`]).
    pub refusal: Option<RecoveryRefusal>,
    /// What the sequence's fencer released.
    pub device: Release<'a, D>,
    /// The [`held_status`] of a restart held behind a bump of unknown reply, where its hand-over failed on every
    /// try.
    pub unpublished: Option<Box<Status>>,
}

/// Publishes the incarnation's `Starting` status, reads its role and runs the sequence of a restart, fresh or
/// retired role through a fencer over `device`. `now_us` is the owner's turn clock: its first reading dates the
/// incarnation's start in `recovery`, and with [`Announce::taken_us`] above zero the later ones bound the wait
/// for the agent's take. A restart that [`recover`] ends held behind a bump of unknown reply hands its
/// [`held_status`] over to the link's cell, dated at one more reading.
///
/// The role read's records select the sequence as [`recover`] states; `execution` is the execution a record of
/// single reach is judged against. The fencer is the reserving one ([`Fencer::new`]), which states the limits
/// alone, so a sequence of single reach refuses at its statement check. A role read that fails ends
/// [`Rerun::Records`] with no device touched.
pub fn begin<'a, P, D, C, S, L, R, K>(
    gate: &HostGate,
    announce: &Announce<'_>,
    (inputs, instance, execution): (&Inputs, &dyn Fn(Host) -> Option<InstanceId>, Execution),
    sources: Sources<'_, S, L, R, K>,
    device: Device<'a, P, C>,
    clock: Box<dyn ServingClock>,
    (recovery, mut now_us): (&mut RecoveryStatus, impl FnMut() -> u64),
) -> Begun<'a, P, D>
where
    P: Platform,
    D: Disk,
    C: Connect<D>,
    S: Store,
    L: WatermarkLog,
    R: HoldSource + HoldRecords,
    K: ControlPlane,
{
    let (shard, holder) = (inputs.shard(), *inputs.holder());
    let (cell, tries) = (&announce.link.status, announce.tries.get());
    let ended = |exit: Exit| {
        Begun::Ended(Box::new(Unbegun {
            cause: Cause::Exit(exit.clone()),
            exit,
            refusal: None,
            device: Release::Unconnected,
            unpublished: None,
        }))
    };
    let started = now_us();
    let starting = Status::idle(shard, holder.volume, announce.run, Phase::Starting);
    if retried(tries, || cell.publish(starting)).is_err() {
        return ended(Exit::Fault(UNANNOUNCED.to_owned()));
    }
    let bound = announce.taken_us.min(STATUS_US);
    while bound > 0 && cell.waiting() && now_us().saturating_sub(started) < bound {
        std::thread::yield_now();
    }
    let (role, volume, record) = match survey(sources.client, shard, &holder) {
        Ok(surveyed) => surveyed,
        Err(_) => return ended(Exit::Rerun(Rerun::Records)),
    };
    let Some(peers) = inputs::peers(&holder, &volume, instance) else {
        return ended(Exit::Fault(MISREAD.to_owned()));
    };
    let Device {
        connect,
        arena,
        clock: steps,
    } = device;
    let fencer = Fencer::new(gate, connect, inputs.limits(), arena, steps);
    let reached = Reached::of(&record, execution);
    let selected = (role, reached);
    let dated = (&mut *recovery, started);
    match recover(
        gate,
        selected,
        (inputs, &peers),
        sources,
        fencer,
        clock,
        dated,
    ) {
        Recovery::Tenure(tenure) => Begun::Tenure { tenure, role },
        Recovery::Ended(ended) => {
            let Ended {
                exit,
                device,
                refusal,
                cause,
            } = *ended;
            let last = held_status((&holder, shard, announce.run), &exit, recovery, now_us());
            Begun::Ended(Box::new(Unbegun {
                cause: cause.unwrap_or_else(|| Cause::Exit(exit.clone())),
                exit,
                refusal,
                device,
                unpublished: last.and_then(|status| hand_over(cell, status, tries).err()),
            }))
        }
        Recovery::Waits => Begun::Waits(role),
    }
}

/// What an incarnation leaves for its caller's stop: the disk side as far as it was released, and the transport
/// beside it where no owner holds it. The caller stops the transport's device as [`Shutdown::transport`] states.
pub enum Held<'s, 'a, 'm, P: Platform, D: Disk, T> {
    /// The driver, with every command of its table ended. Its controller still runs.
    Driver { disk: D, transport: T },
    /// The fencer's table, closed to admission, which still owns a command.
    Table {
        table: CommandTable<'a, D>,
        transport: T,
    },
    /// A volume that did not quiesce within the caller's patience, with its last progress.
    Volume {
        kept: Box<(Volume<'s, 'a, P, D>, QuiesceProgress)>,
        transport: T,
    },
    /// An owner that refused to shut down, with its blockers. The owner holds the transport.
    Owner(Box<(Owner<'s, 'a, 'm, P, D, T>, Blockers)>),
}

impl<'s, 'a, 'm, P: Platform, D: Disk, T> Held<'s, 'a, 'm, P, D, T> {
    /// The custody a shut-down owner leaves: its driver and its transport.
    fn shut(shutdown: Shutdown<'s, P, D, T>) -> Self {
        let Shutdown {
            disk, transport, ..
        } = shutdown;
        Self::Driver { disk, transport }
    }

    /// The custody a teardown leaves: the driver of an owner that shut down, or the owner that refused.
    fn torn(torn: Teardown<'s, 'a, 'm, P, D, T>) -> Self {
        torn.map_or_else(Self::Owner, Self::shut)
    }
}

/// What the one cold fallback of a bring-up that ended short of `Live` came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fell {
    Back(Fallback),
    /// [`fall_back`] unwound. Whether its clear committed is unknown, and the attempt is not repeated.
    Unwound,
}

/// A bring-up that ended short of `Live`, settled.
pub struct Settled<'s, 'a, 'm, P: Platform, D: Disk, T> {
    /// The bring-up's exit, or [`Rerun::Unwound`] where the fallback unwound.
    pub exit: Exit,
    pub cause: Cause,
    pub fallback: Fell,
    /// The held final status whose hand-over failed on every try, for the supervisor's hand-over.
    pub unpublished: Option<Box<Status>>,
    pub held: Held<'s, 'a, 'm, P, D, T>,
}

/// Ends a bring-up that stopped short of `Live`: calls [`fall_back`] once inside an unwind boundary, hands the
/// final status that is left unpublished over to `cell` in up to `tries` tries, and releases the custody down to
/// its driver, an owner through [`teardown`] and a volume through its close, each bounded by `patience_us` on
/// `now_us`. A fallback that unwinds ends [`Rerun::Unwound`] and hands nothing over.
///
/// The cause is the one the bring-up returned ([`Unbrought::cause`]), or else the exit of a fault or of a custody
/// that holds the bare driver, the metadata outcome of a volume in custody, and the open reason of an owner in
/// custody, each read before the release.
pub fn settle<'s, 'a, 'm, P, D, T, S, L>(
    gate: &HostGate,
    mut unbrought: Box<Unbrought<'s, 'a, 'm, P, D, T>>,
    client: &mut Client<S, L>,
    recovery: &mut RecoveryStatus,
    (cell, tries): (&StatusCell, NonZeroU32),
    (now_us, patience_us): (impl FnMut() -> u64, u64),
) -> Settled<'s, 'a, 'm, P, D, T>
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
    S: Store,
    L: WatermarkLog,
{
    let fallen = contain(|| fall_back(gate, &mut unbrought, client, recovery));
    if fallen.is_err() {
        unbrought.exit = Exit::Rerun(Rerun::Unwound);
        unbrought.unpublished = None;
    }
    let Unbrought {
        exit,
        custody,
        unpublished,
        cause,
        ..
    } = *unbrought;
    #[cfg(test)]
    let handing = unpublished.is_some();
    let unpublished = unpublished.and_then(|last| hand_over(cell, *last, tries.get()).err());
    #[cfg(test)]
    if handing && unpublished.is_none() {
        at(Point::Handed);
    }
    let cause = cause.unwrap_or_else(|| match (&exit, &custody) {
        (Exit::Fault(_), _) | (_, Custody::Driver { .. }) => Cause::Exit(exit.clone()),
        (_, Custody::Volume { volume, .. }) => {
            Cause::Open(OpenReason::Metadata(volume.metadata_outcome()))
        }
        (_, Custody::Owner(owner)) => Cause::Open(owner.open_reason()),
    });
    Settled {
        exit,
        cause,
        fallback: fallen.map_or(Fell::Unwound, Fell::Back),
        unpublished,
        held: released(gate, custody, now_us, patience_us),
    }
}

/// The custody of a bring-up that ended short of `Live`, released down to its driver where its owner shut down or
/// its volume quiesced within `patience_us`.
fn released<'s, 'a, 'm, P, D, T>(
    gate: &HostGate,
    custody: Custody<'s, 'a, 'm, P, D, T>,
    mut now_us: impl FnMut() -> u64,
    patience_us: u64,
) -> Held<'s, 'a, 'm, P, D, T>
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    match custody {
        Custody::Driver { disk, transport } => Held::Driver { disk, transport },
        Custody::Owner(owner) => Held::torn(teardown(gate, *owner, now_us, patience_us)),
        Custody::Volume {
            mut volume,
            transport,
        } => {
            let mut out = Vec::with_capacity(16);
            let closed_at = now_us();
            // An unwind of the drain leaves the volume to its release, which hands back a volume that did not
            // quiesce.
            let _ = contain(|| {
                while !matches!(volume.close(), QuiesceProgress::Quiesced(_)) {
                    let now = now_us();
                    if now.saturating_sub(closed_at) > patience_us {
                        break;
                    }
                    let _ = volume.poll_storage(now, &mut out);
                    out.clear();
                }
            });
            match volume.release_driver() {
                Ok((_, disk)) => Held::Driver { disk, transport },
                Err(kept) => Held::Volume { kept, transport },
            }
        }
    }
}

/// What a serving tenure's duties are built from. Each builder's inputs are an option: the duties take a builder
/// exactly where the caller gave its inputs.
pub struct Serving {
    /// Lists the own volume's attachments for the duties' polls; with `None` every poll carries no listing.
    pub plane: Option<Plane>,
    pub bounds: SuffixBounds,
    pub periods: Periods,
    /// The capture policy's configuration and the capture's own headroom (`Duties::capturing`). The policy's side
    /// list is charged to the engine budget ([`Composition::budget`]), and its time ceiling starts at the turn
    /// clock's reading behind the lane's start.
    pub capture: Option<(CaptureConfig, EngineBudget)>,
    /// The cap of a roll at the tenure's bound (`Duties::rolling`).
    pub roll: Option<Deadline>,
    /// The key planned requests are sealed under and the cap of each requested exit (`Duties::requesting`).
    pub requests: Option<(RequestKey, Deadline)>,
    /// The status period of the tenure's publications to the incarnation's link (`Duties::linked`).
    pub status_us: Option<u64>,
}

/// The duties of one serving tenure over `lane`, through [`Duties::new`] and each builder `serving` holds inputs
/// for (FOUR-BUILDERS). The link builder takes the incarnation's link, run and recovery status. `budget` is the
/// engine budget the capture policy's side list is charged to, and `now_us` is the turn clock's reading the
/// policy starts at.
///
/// # Errors
///
/// [`Exit::Fault`] for a capture configuration the policy refuses and for a policy the duties refuse; the lane
/// ends with the duties, so its client is lost.
fn dutied<'l, S, L, P>(
    gates: (&HostGate, StandbyGate),
    lane: Lane<'l, S, L, P>,
    records: Records<'l>,
    serving: Serving,
    (link, run, recovery): (&'l Link, Run, RecoveryStatus),
    (budget, now_us): (&mut EngineBudget, u64),
) -> Result<Duties<'l, S, L, P>, Exit>
where
    S: Store,
    L: WatermarkLog,
    P: Platform,
{
    let Serving {
        plane,
        bounds,
        periods,
        capture,
        roll,
        requests,
        status_us,
    } = serving;
    let mut duties = Duties::new(gates, lane, records, plane, bounds, periods);
    if let Some((config, headroom)) = capture {
        let policy = CapturePolicy::new(config, now_us.saturating_mul(1_000), budget)
            .map_err(|error| Exit::Fault(format!("capture {error:?}")))?;
        duties = (duties.capturing(policy, headroom))
            .map_err(|uncaptured| Exit::Fault(format!("capture {:?}", uncaptured.cause)))?;
    }
    if let Some(deadline) = roll {
        duties = duties.rolling(deadline);
    }
    if let Some((key, deadline)) = requests {
        duties = duties.requesting(key, deadline);
    }
    Ok(match status_us {
        Some(status_us) => duties.linked(Linked {
            link,
            run,
            status_us,
            recovery: Some(recovery),
        }),
        None => duties,
    })
}

/// What one incarnation runs over: its run and link, the records and the store it recovers through, the device it
/// fences and attaches, and what it serves with.
pub struct Composition<'r, 's, 'a, 'm, 'l, P: Platform, C, T, S: Store, L: WatermarkLog, R, K> {
    pub announce: Announce<'l>,
    pub inputs: &'r Inputs,
    /// The verified instance of each standby host the caller expects on the volume, as `inputs::peers` and the
    /// duties' polls take it.
    pub instance: &'l dyn Fn(Host) -> Option<InstanceId>,
    /// The execution a shard record of single reach is judged against.
    pub execution: Execution,
    pub client: Client<S, L>,
    pub local: &'r mut R,
    pub plane: &'r mut K,
    pub refusals: &'r mut Refusals,
    pub device: Device<'a, P, C>,
    /// The tenure's serving clock.
    pub clock: Box<dyn ServingClock>,
    /// The volume's recovery status, which the supervisor keeps across incarnations.
    pub recovery: &'r mut RecoveryStatus,
    pub attachment: Attachment<'s, P>,
    pub endpoint: Endpoint<'r, 'm, 'a, T>,
    /// The engine budget the volume's attach, the owner and the capture policy charge.
    pub budget: &'r mut EngineBudget,
    pub serving: Serving,
    /// Ends a serving tenure and a park when set. The sequence and the bring-up read no stop: a caller that
    /// stops a bring-up withdraws the attachment's storage from its `now_us`, as [`bring_up`] states, in the
    /// readings between the storage's issue and the call of `lane`, which marks the owner `Live`. Behind that
    /// call the flag ends the tenure, and a withdrawal would withhold a serving owner's storage.
    pub stop: &'r AtomicBool,
    /// Takes the tenure's recovery line, as [`serve`] writes it.
    pub record: &'r mut dyn std::io::Write,
    /// Takes the line of a bring-up held on a clock refusal, as [`Handover::sink`] states.
    pub sink: &'r mut dyn std::io::Write,
    /// The drain bound of each teardown, in microseconds of the turn clock.
    pub patience_us: u64,
}

/// How an incarnation's open ended: warm, cold or fresh at the `(g, a)` its tenure serves at, or refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opening {
    Warm(ShardGeneration, ActivatedEpoch),
    Cold(ShardGeneration, ActivatedEpoch),
    Fresh(ShardGeneration, ActivatedEpoch),
    Refused(Cause),
}

impl Opening {
    /// The opening `tenure` makes once its owner is `Live` and its duties are built, at the tenure's `(g, a)`:
    /// warm where its authority carried a warm source, fresh for a fresh role, and cold otherwise.
    pub fn accepted<P: Platform, D>(tenure: &Tenure<'_, P, D>, role: Role) -> Self {
        let (g, a) = tenure.session();
        match (tenure.opens_warm(), role) {
            (true, _) => Self::Warm(g, a),
            (false, Role::Fresh) => Self::Fresh(g, a),
            (false, _) => Self::Cold(g, a),
        }
    }
}

/// One incarnation's end.
pub struct Ending<S, L, Z, T> {
    /// The incarnation's one exit (ONE-EXIT).
    pub exit: Exit,
    /// How the park behind an exit that parks ended: [`Rerun::RoleChanged`], [`Rerun::Records`] or
    /// [`Exit::Stopped`]. `None` where the incarnation did not park.
    pub left: Option<Exit>,
    pub open: Opening,
    /// The class of the sequence's own refusal, as the volume's recovery status took it ([`Ended::refusal`]);
    /// `None` for an end no sequence's refusal made.
    pub refusal: Option<RecoveryRefusal>,
    /// The outcome of the cold fallback, for a bring-up that ended short of `Live`.
    pub fallback: Option<Fell>,
    /// The final status whose hand-over failed on every try, for the supervisor's hand-over before the volume's
    /// next incarnation starts. `None` once the cell took the parked status of a park, which is built on it.
    pub unpublished: Option<Box<Status>>,
    /// What became of the custody the incarnation left.
    pub stopped: Stopped<Z, T>,
    /// The store client, where it survived: a lane that failed to start, duties that refused their capture
    /// policy and a lane whose end unwound drop it.
    pub client: Option<Client<S, L>>,
}

/// What became of the custody an incarnation left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped<Z, T> {
    /// The caller's stop took the custody and returned this.
    Custody(Result<(), Z>),
    /// The incarnation took no custody, so no stop ran and its transport returns.
    Nothing(T),
}

/// What [`incarnate`] returns.
pub enum Incarnated<S, L, Z, T> {
    /// The records name this host standby or name it in no role: the incarnation published its `Starting` status,
    /// ran no sequence and touched no device, and returns its store client and its transport. The wait of such a
    /// role is [`stand_by`](super::recover::stand_by), which the driver does not run: a caller that stands by
    /// calls it over a fencer and a serving clock of its own, since [`begin`] consumed the incarnation's.
    Waits {
        role: Role,
        client: Client<S, L>,
        transport: T,
    },
    Ended(Ending<S, L, Z, T>),
}

/// Runs one incarnation to its one exit: [`begin`]; for a tenure, [`bring_up`], and [`settle`] where the bring-up
/// ends short of `Live`; for a `Live` owner, the store lane's start through `lane`, the duties, [`serve`] and the
/// lane's end; and for an exit that parks, the parked status and the wait, with no second recovery.
///
/// `now_us` is the owner's turn clock, the one timeline of every phase. `lane` starts the store lane over the
/// client, so a thread scope stays with the caller; a start that fails drops the client and ends the tenure with
/// [`Exit::Fault`] before it serves, as duties that refuse their capture policy do, and a start or a build of
/// the duties that unwinds ends it [`Rerun::Unwound`], each through the owner's teardown and the caller's stop.
/// `opened` takes the open's outcome exactly once for each open, at the point the open ends: an accepted open
/// behind the duties' build and ahead of the first serving turn, and a refused one ahead of the caller's stop and
/// of a park. A caller that reports an open reports it from that call, since the result returns only once the
/// process stops serving or leaves its park. `hook` runs on the owner's thread in each serving turn behind the
/// duties' turn, bounded as [`serve`] states for its duties; the turn's exit is the duties', or else the hook's.
/// `stop` is the caller's proven stop of the custody the incarnation leaves (STOP-BEFORE-WAIT): it runs exactly
/// once on each path that took a custody, ahead of the lane's end and of a park, and on no path that took none.
/// Where it returns an error no park follows, the incarnation issues no later device command, and the result
/// carries the error; the custody stays as the closure left it. `park` returns once a view period passed, as
/// [`wait`] takes it. `opened`, `stop` and `park` run outside every unwind boundary of the incarnation: an unwind
/// of one of them leaves through `incarnate`.
///
/// The open is accepted once the owner is `Live` and its duties are built, as [`Opening::accepted`] states.
/// Every other end is a refused open with its [`Cause`]: the one [`begin`] or [`settle`] returned, or else the
/// fault that kept the duties from their build. A restart held behind a bump of unknown reply hands over as
/// [`begin`] states, a bring-up that ended short hands over as [`settle`] states, and a serving tenure hands over
/// the status its last turn left unpublished; each that fails on every try comes back in
/// [`Ending::unpublished`].
pub fn incarnate<'s, 'a, 'm, 'l, P, D, C, T, S, L, R, K, Z>(
    (gate, standby): (&HostGate, StandbyGate),
    incarnation: Composition<'_, 's, 'a, 'm, 'l, P, C, T, S, L, R, K>,
    mut now_us: impl FnMut() -> u64,
    (lane, opened): (
        impl FnOnce(Client<S, L>) -> std::io::Result<Lane<'l, S, L, P>>,
        impl FnOnce(&Opening),
    ),
    mut hook: impl FnMut(&mut Owner<'s, 'a, 'm, P, D, T>, &Duties<'l, S, L, P>, u64) -> Option<Exit>,
    stop: impl FnOnce(Held<'s, 'a, 'm, P, D, T>) -> Result<(), Z>,
    park: impl FnMut(),
) -> Incarnated<S, L, Z, T>
where
    P: Platform + 'l,
    D: Disk,
    C: Connect<D>,
    T: Datagrams<'a>,
    S: Store,
    L: WatermarkLog,
    R: HoldSource + HoldRecords,
    K: ControlPlane,
{
    let Composition {
        announce,
        inputs,
        instance,
        execution,
        mut client,
        local,
        plane,
        refusals,
        device,
        clock,
        recovery,
        attachment,
        endpoint,
        budget,
        serving,
        stop: stopping,
        record,
        sink,
        patience_us,
    } = incarnation;
    let (shard, holder) = (inputs.shard(), *inputs.holder());
    let (cell, run, tries) = (&announce.link.status, announce.run, announce.tries.get());
    let mut opened = Some(opened);
    let mut refusal = None;
    let unstopped = 'ended: {
        let sources = Sources {
            client: &mut client,
            local,
            plane,
            refusals,
        };
        let selecting = (inputs, instance, execution);
        let dated = (&mut *recovery, &mut now_us);
        let begun = begin(gate, &announce, selecting, sources, device, clock, dated);
        let (tenure, role) = match begun {
            Begun::Waits(role) => {
                return Incarnated::Waits {
                    role,
                    client,
                    transport: endpoint.transport,
                };
            }
            Begun::Tenure { tenure, role } => (tenure, role),
            Begun::Ended(ended) => {
                let Unbegun {
                    exit,
                    cause,
                    refusal: refused,
                    device,
                    unpublished,
                } = *ended;
                refusal = refused;
                let transport = endpoint.transport;
                let held = match device {
                    Release::Driver(disk) => Ok(Held::Driver { disk, transport }),
                    Release::Outstanding(table) => Ok(Held::Table { table, transport }),
                    Release::Unconnected => Err(transport),
                };
                break 'ended Unstopped {
                    exit,
                    open: Opening::Refused(cause),
                    fallback: None,
                    unpublished,
                    held,
                    store: Kept::Client(client),
                    last: None,
                };
            }
        };
        let accepted = Opening::accepted(&tenure, role);
        let handover = Handover {
            holder,
            shard,
            run,
            status: cell,
            recovery: *recovery,
            tries,
            sink,
        };
        let brought = bring_up(
            gate,
            *tenure,
            attachment,
            endpoint,
            budget,
            None,
            &mut now_us,
            handover,
        );
        let owner = match brought {
            Ok(owner) => owner,
            Err(unbrought) => {
                #[cfg(test)]
                at(Point::Unbrought);
                let bounded = (&mut now_us, patience_us);
                let settled = settle(
                    gate,
                    unbrought,
                    &mut client,
                    recovery,
                    (cell, announce.tries),
                    bounded,
                );
                break 'ended Unstopped {
                    exit: settled.exit,
                    open: Opening::Refused(settled.cause),
                    fallback: Some(settled.fallback),
                    unpublished: settled.unpublished,
                    held: Ok(settled.held),
                    store: Kept::Client(client),
                    last: None,
                };
            }
        };
        let records = Records { holder, instance };
        let linking = (announce.link, run, *recovery);
        // One boundary holds the lane's start and the duties' build, so an unwind of either ends the tenure
        // through the owner's teardown.
        let built = contain(|| {
            let started = lane(client);
            let lane = started.map_err(|error| Exit::Fault(format!("lane {:?}", error.kind())))?;
            let charged = (&mut *budget, now_us());
            dutied((gate, standby), lane, records, serving, linking, charged)
        });
        let mut duties = match built.unwrap_or(Err(Exit::Rerun(Rerun::Unwound))) {
            Ok(duties) => duties,
            Err(fault) => {
                let torn = teardown(gate, owner, &mut now_us, patience_us);
                break 'ended Unstopped {
                    open: Opening::Refused(Cause::Exit(fault.clone())),
                    exit: fault,
                    fallback: None,
                    unpublished: None,
                    held: Ok(Held::torn(torn)),
                    store: Kept::Lost,
                    last: None,
                };
            }
        };
        if let Some(opened) = opened.take() {
            opened(&accepted);
        }
        let turns = |owner: &mut Owner<'s, 'a, 'm, P, D, T>, now| {
            let duty = duties.turn(owner, now);
            let hooked = hook(owner, &duties, now);
            duty.or(hooked)
        };
        let served = serve(
            gate,
            owner,
            stopping,
            &mut now_us,
            turns,
            record,
            patience_us,
        );
        let (exit, held) = match served {
            Served::Ended { exit, shutdown } => (exit, Held::shut(*shutdown)),
            Served::Kept { ending, kept } => (ending, Held::Owner(kept)),
        };
        let unpublished = duties.take_unpublished();
        Unstopped {
            exit,
            open: accepted,
            fallback: None,
            unpublished: unpublished.and_then(|last| hand_over(cell, last, tries).err()),
            held: Ok(held),
            last: duties.ending_status(),
            store: Kept::Duties(Box::new(duties)),
        }
    };
    let Unstopped {
        exit,
        open,
        fallback,
        unpublished,
        held,
        store,
        last,
    } = unstopped;
    if let Some(opened) = opened {
        opened(&open);
    }
    let stopped = match held {
        Ok(held) => Stopped::Custody(stop(held)),
        Err(transport) => Stopped::Nothing(transport),
    };
    let mut client = match store {
        Kept::Client(client) => Some(client),
        Kept::Duties(duties) => {
            #[cfg(test)]
            at(Point::LaneEnds);
            // The lane's end resumes a panic of its thread, behind which the client is lost.
            contain(|| duties.end()).ok()
        }
        Kept::Lost => None,
    };
    let proven = !matches!(stopped, Stopped::Custody(Err(_)));
    let mut unpublished = unpublished;
    let left = match client.as_mut() {
        Some(client) if exit.parks() && proven => {
            let starting = Status::idle(shard, holder.volume, run, Phase::Starting);
            let status = last.unwrap_or(starting).parked(&exit);
            let parking = (inputs, cell, status);
            let (left, taken) = parked(gate, parking, client, stopping, park);
            if taken {
                unpublished = None;
            }
            Some(left)
        }
        _ => None,
    };
    Incarnated::Ended(Ending {
        exit,
        left,
        open,
        refusal,
        fallback,
        unpublished,
        stopped,
        client,
    })
}

/// Where the store client stands when an incarnation's work ends.
enum Kept<'l, S, L, P: Platform> {
    Client(Client<S, L>),
    /// The tenure's duties hold the lane, whose end returns the client.
    Duties(Box<Duties<'l, S, L, P>>),
    Lost,
}

/// An incarnation's end ahead of the caller's stop, the lane's end and the park.
struct Unstopped<'s, 'a, 'm, 'l, P: Platform, D: Disk, T, S, L> {
    exit: Exit,
    open: Opening,
    fallback: Option<Fell>,
    unpublished: Option<Box<Status>>,
    /// The custody for the caller's stop, or the transport where the phases took none.
    held: Result<Held<'s, 'a, 'm, P, D, T>, T>,
    store: Kept<'l, S, L, P>,
    /// The status of the turn that ended a serving tenure, which a park publishes on.
    last: Option<Status>,
}

/// Holds a process whose incarnation ended through an exit that parks: publishes `status`, its parked status,
/// to `cell`, again before each period until the cell takes it, since that status exempts the process from the
/// agent's silence rule; reads the role the records name for the host as the park begins; and waits in [`wait`]
/// until that role changes or `stop` is set. A `stop` that is set as the park begins ends it ahead of its first
/// role read. The park issues role reads alone. A role read that fails on a withdrawn client ends it
/// [`Rerun::Records`], and one that fails on a usable client is read again a period later. Returns how the park
/// ended and whether the cell took the parked status.
fn parked<S: Store, L: WatermarkLog>(
    gate: &HostGate,
    (inputs, cell, status): (&Inputs, &StatusCell, Status),
    client: &mut Client<S, L>,
    stop: &AtomicBool,
    mut period: impl FnMut(),
) -> (Exit, bool) {
    let (shard, holder) = (inputs.shard(), inputs.holder());
    let pending = Cell::new(Some(status).filter(|status| !cell.publish(*status)));
    let mut period = || {
        pending.set(pending.get().filter(|status| !cell.publish(*status)));
        period();
    };
    let left = 'left: {
        let waiting = loop {
            if stop.load(Ordering::Acquire) {
                break 'left Exit::Stopped;
            }
            match survey(client, shard, holder) {
                Ok((role, ..)) => break role,
                Err(_) if client.withdrawn() => break 'left Exit::Rerun(Rerun::Records),
                Err(_) => period(),
            }
        };
        wait(gate, waiting, (shard, holder), client, stop, &mut period)
    };
    (left, pending.get().is_none())
}

/// A point inside an incarnation at which a test build runs the hook its caller planted in [`AT`].
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Point {
    /// [`incarnate`] took a bring-up that ended short of `Live`, ahead of [`settle`] and its fallback.
    Unbrought,
    /// [`settle`] handed a final status over to the cell.
    Handed,
    /// [`incarnate`] ends the store lane next, behind the caller's stop.
    LaneEnds,
}

/// The hook a test build plants for the points inside an incarnation.
#[cfg(test)]
pub(crate) type Planted = Box<dyn FnMut(Point)>;

#[cfg(test)]
thread_local! {
    pub(crate) static AT: std::cell::RefCell<Option<Planted>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn at(point: Point) {
    AT.with(|hook| {
        if let Some(hook) = hook.borrow_mut().as_mut() {
            hook(point);
        }
    });
}

#[cfg(test)]
#[path = "incarnation_tests.rs"]
mod tests;
