//! [`bring_up`] takes the [`Tenure`] that [`recover`](super::recover::recover) returned to a `Live` owner endpoint
//! over that tenure's volume. [`serve`] polls that owner until one [`Exit`] ends its tenure and tears it down,
//! [`turn`] is one serving turn of that loop, for a caller that steps its owners itself, and
//! [`wait`] holds a process with no tenure, rereading its role once per view period.
//!
//! Invariants:
//!
//! - FENCE-BEFORE-USE: [`bring_up`] installs the tenure's coverage fencing before the owner's first poll, so the
//!   fencing covers every FILL and INVALIDATE the tenure admits.
//! - ONE-ATTACH: an incarnation attaches its volume once and reaches `Live` only through the bootstrap of that
//!   attach.
//! - SHAPE-BEFORE-ATTACH: [`bring_up`] calls `HostGate::admit` on the storage, the arena, the driver, the table
//!   depth and the host's grant before [`Volume::attach`]. The gate derives the shape from what the driver grants
//!   and from that grant, and holds the other three to it. A refusal yields [`Exit::Fault`] and returns the
//!   driver in [`Custody::Driver`]. Behind the attach the bring-up holds the volume to the open writes of the
//!   derived shape (`Volume::bound_open_writes`), ahead of the owner's start and so of the first fill.
//! - LOWER-COUNTS: where the driver keeps fewer commands than the start asked, the gate returns the shape of
//!   the driver's own queue. [`bring_up`] attaches with that shape's table depth and read share, under a tick
//!   whose bursts are held to that shape's, and starts the owner under the plan's configuration lowered to that
//!   shape's GETs and PUTs. The storage, the arena and the
//!   index stand as the start built them: each of their counts is at or above the lower one.
//! - STOP-TAKES-TERMINALS: [`bring_up`] arms each volume it attaches to take the terminals of its open commands
//!   at its close ([`STOP_WAIT_US`], `Volume::take_terminals_at_close`). An owner's stop, a withdrawal and a
//!   serving window that ended all end through the owner's close and its turns, and a bring-up that ends with
//!   its volume and no owner through that volume's close, so each leaves the driver running for the open
//!   commands' terminals for that bound at the most and disables a controller that holds none where they
//!   came. The owner closes its admission and ends every request ahead of the volume's close, and its
//!   publication refuses behind a close, so a terminal taken in the wait answers no request and publishes
//!   nothing. A tenure whose withdrawal named a successor does not wait.
//!   Before the owner closes the volume, [`teardown`] seals the suffix log and waits until its sealed blocks
//!   are durable. The wait lasts at most half of `patience_us`, except when `blocks > 0` and `log.pending()` is
//!   false; then the limit is `patience_us / 4 * 3`.
//! - CUSTODY-RETURNS: a bring-up that ends short of `Live` returns the transport and the value that holds the
//!   driver, in [`Custody`], so the caller can stop the driver.
//! - HOST-LOSS-KEEPS-VOLUME: a bring-up that ends short of `Live` requests a flip only where the tenure's authority
//!   withdrew with one or the volume shows another build's format to a tenure of shared reach. When the bootstrap
//!   or the replay ends short of `Live`, a withdrawal that requested a flip yields [`Exit::Retire`] at its target,
//!   and a volume of another build's format yields the exit STORED-FORMAT-RETIRES gives it. A refused setup step
//!   yields [`Exit::Fault`], and a turn that unwinds yields [`Rerun::Unwound`].
//! - HELD-LOAD: a bring-up that ends [`Exit::Held`] over a warm load that ended refused returns the owner, which
//!   holds the load's ending, the refusal of an `Unloadable` one, the retention account and the read count. A load
//!   that ended `Collided` or `MetadataFailed` counts as refused here once its account is decided.
//!   [`bring_up`] reads them
//!   ([`Unbrought::refused_load`]). For a refused warm load with `Exit::Held`, [`bring_up`] builds the final status
//!   from [`Unbrought::refused_load`] and the volume's recovery status ([`held_load_status`]). When
//!   [`Unbrought::verdict`] returns `Some(Verdict::Drop)`, [`bring_up`] retains the final status for
//!   [`fall_back`](super::fallback::fall_back). Otherwise, [`bring_up`] attempts [`hand_over`] to the incarnation's
//!   status cell before returning.
//!   A hand-over that failed on every try comes back
//!   in [`Unbrought::unpublished`].
//! - EARLY-END: two more ends of a bring-up hand a final status over to the incarnation's status cell, with the
//!   report entry of what the incarnation observed, as `recover` states them: a setup fault, which [`bring_up`]
//!   hands over where its setup returns (`setup_fault_status`), and a hold short of `Live`
//!   over a root of an unsupported version, which `ended_short` hands over (`unsupported_status`). A hand-over
//!   that failed on every try comes back in [`Unbrought::unpublished`]. `ended_short` also hands over the
//!   EARLY-END status that `held_back_status` builds when the volume guard holds back the first format before
//!   `Live`. A request to retire hands nothing over: `ended_short` builds its parked status from the owner in
//!   custody and returns it in [`Unbrought::requested`], for the park to publish (REQUEST-PARK in `recover`).
//! - PAIRED-HAND-OVER: each status of HELD-LOAD, of EARLY-END and of REQUEST-PARK that a bring-up builds, and the
//!   line a clock refusal writes, names the shard and the volume of its [`Handover`]. [`bring_up`] ahead of its
//!   first turn, and `ended_short` behind the last one, hold those two names once to the shard and the active
//!   volume of the tenure's session ([`Handover::pairs`]). Under a hand-over that names another shard or another
//!   volume, the bring-up builds no such status, hands nothing over, retains nothing for the fallback and writes
//!   no line: an entry or a line under those names would state that the named shard's owner examined the named
//!   volume, which the session that ended did not. The exit, the fallback's verdict and the custody stand as
//!   under a hand-over that names the session.
//! - DECIDE-BEFORE-HAND-OVER: before it builds a held load's final status, [`bring_up`] takes the cold fallback's
//!   verdict ([`fallback::verdict`](super::fallback::verdict)) from the owner in its custody and returns it in
//!   [`Unbrought::verdict`]. [`fall_back`](super::fallback::fall_back) moves a retained final status to
//!   [`Unbrought::unpublished`] when the clear does not commit.
//! - STORED-FORMAT-RETIRES: a bootstrap that ends `MetadataOutcome::ForeignFormat`, a root pair whose whole root
//!   another encoding version wrote, under an authority that stands yields [`Exit::Retire`] at the tenure's
//!   `(g, owner, E)`, the request a restart refused on `restart::Check::Volume` raises: no retry changes a stored
//!   format, and the remedy is the volume's retirement to the spare. Where that authority's basis is the record (a
//!   single-reach tenure, whatever its label), the same end yields [`Exit::Fault`] with [`SINGLE_REACH_FOREIGN`]
//!   in place of the retirement request, and the process ends. An authority that withdrew with no flip request, or
//!   closed, holds, and the next tenure of shared reach that attaches the volume raises the request. A root whose
//!   version field is damaged reads `Unsupported`, a root slot whose read failed reads `SlotUnreadable`, beside a
//!   whole root of another version included, and a slot that fails its identity reads `Unloadable`; each holds,
//!   since none shows the format.
//!   `short_of_live` gives a withdrawn authority's flip request precedence over the root's outcome: `Exit::Retire(flip)`.
//! - ONE-ARENA: the volume attaches over the arena the tenure's fencer built its table over, the one whose memory
//!   the recovered driver registered.
//! - ONE-EXIT, NoPredecessorEffectAfterFB: [`serve`] ends its tenure through one [`Exit`], then closes the owner
//!   and polls until [`Owner::blockers`] reports nothing, a close or a poll unwinds, or the caller's patience ends.
//!   [`Owner::shutdown`] follows and returns the driver and the transport for the proven stop only for an owner
//!   with no blocker, and [`serve`] returns the exit as the caller's to act on only beside those parts
//!   ([`Served::Ended`]); any other owner comes back whole ([`Served::Kept`]).
//! - ROLE-BOUND: a tenure whose authority observed a later tenure ends `Deposed` with no retirement request of its
//!   own; a tenure whose planned transfer the store acknowledged ends `Stopped`, with no retirement request, though
//!   its committed record shows the later tenure. [`wait`] issues only role reads: no store write and no device command. A role read that raises the
//!   client's watermark records it in the client's host-local log.

use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, Ordering};

use super::agent::PROGRESS_US;
use super::cause;
use super::duties::STATUS_US;
use super::exit::{Exit, Refusal, Rerun};
use super::fallback::{Decided, Verdict, verdict};
use super::gate::HostGate;
use super::link::{Run, Status, StatusCell};
use super::recover::{
    Role, Tenure, hand_over, held_back_status, held_load_status, setup_fault_status,
    short_request_status, survey, suspended_status, unsupported_status,
};
use super::renewal::Renewal;
use super::time_namespace;
use crate::entropy::{EntropyError, nonce_from, os_entropy};
use crate::failover::poll::Holder;
use crate::failover::records::{Label, LabelState, ShardRecord, VolumeRecord};
use crate::failover::report::{Ended, Phase, RecoveryStatus, Withdrawal};
use crate::failover::retire::Target;
use crate::failover::serving::{Cause, State};
use crate::net::ownership::Shard;
use crate::net::{
    Blockers, Bundle, Datagrams, DrainStage, Handoff, Keys, Owner, OwnerConfig, PacketPool,
    PressureRefusals, Shutdown, Tail,
};
use crate::storage::portable::ClockReason;
use crate::storage::store::{Client, Read, Store, StoreError, WatermarkLog};
use crate::storage::{
    AuthorityReport, Basis, CaptureError, Counts, Disk, EngineBudget, FillHold, FormatId,
    HeldCause, HostGrant, Labeled, LoadCause, LoadRefusal, MetadataOutcome, OpenReason,
    PhysicalClock, Platform, RECOVERY_PHASES, Readiness, RecoveryPhase, Storage, SuffixLog,
    TickConfig, Volume, contain,
};

/// The storage side of one attach, as [`Volume::attach`] takes it; the arena comes with the [`Tenure`].
pub struct Attachment<'s, P: Platform> {
    pub storage: &'s Storage<P>,
    pub clock: Box<dyn PhysicalClock>,
    pub depth: u16,
    /// What the host grants the owner and what is stated of its volume: the gate derives the attach shape from
    /// it and from the driver's grant.
    pub grant: HostGrant,
    pub tick: TickConfig,
}

/// The network side of one owner, as [`Owner::start`] takes it.
pub struct Endpoint<'k, 'm, 'a, T> {
    pub config: OwnerConfig,
    pub keys: Keys<'k>,
    pub transport: T,
    pub receive: &'m PacketPool<'a>,
    pub body_check_cpus: Vec<usize>,
}

/// The custody a failed [`bring_up`] returns. The caller stops a `Driver` directly, a `Volume` after its quiesced
/// `Volume::release_driver`, and an `Owner` after the owner's teardown. A `Volume` from a refused registration or
/// owner start comes back after the storage's one facade dropped, which closes the storage's admission for the rest
/// of its life, so the volume serves only its release.
pub enum Custody<'s, 'a, 'm, P: Platform, D: Disk, T> {
    Driver {
        disk: D,
        transport: T,
    },
    Volume {
        volume: Box<Volume<'s, 'a, P, D>>,
        transport: T,
    },
    Owner(Box<Owner<'s, 'a, 'm, P, D, T>>),
}

/// A bring-up that ended short of `Live`: the incarnation's [`Exit`] and the custody it holds.
///
/// [`Unbrought::verdict`] returns the stored verdict to every holder:
///
/// ```
/// use kestrike::host::fallback::Verdict;
/// use kestrike::host::serve::Unbrought;
/// use kestrike::net::Datagrams;
/// use kestrike::storage::{Disk, Platform};
/// fn read<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
///     unbrought: &Unbrought<'_, 'a, '_, P, D, T>,
/// ) -> Option<Verdict> {
///     unbrought.verdict()
/// }
/// ```
///
/// Only code in this module or its descendants can assign directly to the `verdict` field:
///
/// ```compile_fail,E0616
/// use kestrike::host::serve::Unbrought;
/// use kestrike::net::Datagrams;
/// use kestrike::storage::{Disk, Platform};
/// fn assign<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
///     unbrought: &mut Unbrought<'_, 'a, '_, P, D, T>,
/// ) {
///     unbrought.verdict = None;
/// }
/// ```
///
/// [`Unbrought::requested`] returns the parked status of the bring-up's request to every holder:
///
/// ```
/// use kestrike::host::link::Status;
/// use kestrike::host::serve::Unbrought;
/// use kestrike::net::Datagrams;
/// use kestrike::storage::{Disk, Platform};
/// fn read<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
///     unbrought: &Unbrought<'_, 'a, '_, P, D, T>,
/// ) -> Option<Status> {
///     unbrought.requested()
/// }
/// ```
///
/// Only code in this module or its descendants can assign directly to the `requested` field, so no holder gives
/// a bring-up a parked status that its end did not build:
///
/// ```compile_fail,E0616
/// use kestrike::host::serve::Unbrought;
/// use kestrike::net::Datagrams;
/// use kestrike::storage::{Disk, Platform};
/// fn assign<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
///     unbrought: &mut Unbrought<'_, 'a, '_, P, D, T>,
/// ) {
///     unbrought.requested = None;
/// }
/// ```
pub struct Unbrought<'s, 'a, 'm, P: Platform, D: Disk, T> {
    pub exit: Exit,
    pub custody: Custody<'s, 'a, 'm, P, D, T>,
    /// A final status of HELD-LOAD or of EARLY-END that awaits its hand-over by the supervisor that receives the
    /// incarnation's end, before the volume's next incarnation starts (STARTING-ORDER in [`super`]): the status
    /// whose hand-over failed on every try, or the status [`fall_back`](super::fallback::fall_back) released after
    /// a clear that did not commit.
    pub unpublished: Option<Box<Status>>,
    /// The typed cause of a refused [`Volume::attach`]: its `AttachError`, as [`OpenReason::Attach`]. It stays
    /// where the unused authority unwound as it dropped behind that refusal, beside the exit [`Rerun::Unwound`].
    /// `None` for every other end, but a start-up refused ahead of the attach whose unused authority unwound as
    /// it dropped:
    /// it keeps the fault it ended with here, as [`cause::Cause::Exit`], beside its exit [`Rerun::Unwound`]. A refused facade issue, registration, owner start or coverage install reaches the result
    /// as the text of its [`Exit::Fault`] alone, and an end short of `Live` is named by the exit and the custody.
    pub cause: Option<cause::Cause>,
    /// The parked status of a bring-up that ended with a request to retire (REQUEST-PARK in
    /// [`recover`](mod@super::recover)), built from the owner in custody and published by nothing here: the park
    /// behind this end publishes it, where the end's settling keeps the exit. `None` for every other end. Only
    /// this module assigns it, so a holder of the end reads the status its bring-up built and gives it no other
    /// ([`Unbrought::requested`]).
    requested: Option<Status>,
    /// The final status [`bring_up`] retains under a verdict of [`Verdict::Drop`] until
    /// [`fall_back`](super::fallback::fall_back) settles it.
    withheld: Option<Box<Status>>,
    /// The cold fallback's verdict ([`fallback::verdict`](super::fallback::verdict)) for a bring-up that ended
    /// [`Exit::Held`] at its tenure with a stored read naming a checkpoint (DECIDE-BEFORE-HAND-OVER), which
    /// [`fall_back`](super::fallback::fall_back) acts on; `None` for every other end.
    verdict: Option<Decided>,
}

impl<'a, P: Platform, D: Disk, T: Datagrams<'a>> Unbrought<'_, 'a, '_, P, D, T> {
    /// What the returned owner reports of a warm load that ended refused ([`Owner::refused_load`]), for the final
    /// status [`held_load_status`] builds while the custody holds the owner; `None` for a bring-up that returned no
    /// owner or whose load ended otherwise, a `Collided` or `MetadataFailed` load with no decided account included.
    pub fn refused_load(&self) -> Option<crate::failover::report::RefusedLoad> {
        match &self.custody {
            Custody::Owner(owner) => owner.refused_load(),
            Custody::Driver { .. } | Custody::Volume { .. } => None,
        }
    }
}

/// Where [`bring_up`] hands over the final status of a bring-up held on a refused warm load (HELD-LOAD) or of an
/// end of EARLY-END, and what that status names beside what its end observed. The caller names the shard and the
/// volume of the tenure it brings up: under any other pair the bring-up builds no status and no line
/// (PAIRED-HAND-OVER).
pub struct Handover<'w> {
    /// The holder of the tenure's volume, which the status and its entry name.
    pub holder: Holder,
    /// The tenure's shard.
    pub shard: Shard,
    /// The incarnation's process id and incarnation, as its `Starting` status carried them.
    pub run: Run,
    pub ended: Option<Ended>,
    /// The status cell of the incarnation's link.
    pub status: &'w StatusCell,
    /// The volume's recovery status as [`recover`](super::recover::recover) or
    /// [`stand_by`](super::recover::stand_by) left it for the sequence that acquired the tenure
    /// (STATUS-FOLLOWS-SEQUENCE). A final entry's recovery part is what it reads at the bring-up's last reading
    /// of its turn clock; a setup fault's entry, which no reading dates, carries none.
    pub recovery: RecoveryStatus,
    /// The tries [`hand_over`] takes.
    pub tries: u32,
    /// When a clock refusal holds bring-up during a warm load, under a hand-over that names the tenure's shard
    /// and volume (PAIRED-HAND-OVER), [`bring_up`] offers `sink` the following line-feed-terminated record:
    ///
    /// ```text
    /// line=held-load shard=<s> volume=<id> generation=<g> owner=<host> attempts=<E> pid=<pid> incarnation=<n> refusal=<LoadRefusal> cause=Clock reason=<class> sub_reason=<sub-reason>
    /// ```
    ///
    /// Before hand-over, on its own thread, [`bring_up`] offers the entire record to `sink` in a single `write` call,
    /// so a short write emits only a prefix of the record. The caller supplies a sink that never blocks, in its
    /// call and in the drop of what it answers. [`bring_up`] drops that answer on its own thread with the owner in
    /// custody, inside an unwind boundary that drops the payload of an unwind it catches there too, and it ends
    /// no wait of the call or of either drop. A sink that reaches a descriptor of the process also needs
    /// `SIGXFSZ`, `SIGPIPE` and `SIGTTOU` ignored for the process, or blocked on each thread that writes to it and
    /// left blocked for the thread's life. The default action of `SIGXFSZ` and of `SIGPIPE` ends the process with
    /// its custody held, and an unblock delivers the signal a refused write left pending. `SIGTTOU` answers a
    /// background job's write to its controlling terminal while the terminal's `TOSTOP` is set, unless the job's
    /// process group is orphaned, and its default action stops the whole process, the owner's thread with the
    /// thread that wrote, until it is continued.
    pub sink: &'w mut dyn std::io::Write,
}

/// The private field of `Keeper` confines calls of [`Owner::warm_read`] to this module.
pub(crate) struct Keeper(());

impl Handover<'_> {
    /// Whether this hand-over names the shard and the active volume of `session`, the session of the tenure its
    /// bring-up runs (PAIRED-HAND-OVER).
    fn pairs(&self, session: &crate::storage::Session) -> bool {
        session.shard() == self.shard && session.active() == self.holder.volume
    }
}

pub(super) fn take_named<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
) -> Option<Read<ShardRecord>> {
    owner.warm_read(&Keeper(())).take()
}

pub(super) fn named_read<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
) -> Option<Read<ShardRecord>> {
    owner.warm_read(&Keeper(())).clone()
}

impl<'a, P: Platform, D: Disk, T: Datagrams<'a>> Unbrought<'_, 'a, '_, P, D, T> {
    #[cfg(test)]
    pub(super) fn name(&mut self, read: Read<ShardRecord>) {
        if let Custody::Owner(owner) = &mut self.custody {
            *owner.warm_read(&Keeper(())) = Some(read);
        }
    }

    #[cfg(test)]
    pub(super) fn decide(&mut self, decided: Decided) {
        self.verdict = Some(decided);
    }

    #[cfg(test)]
    pub(super) fn withhold(&mut self, status: Status) {
        self.withheld = Some(Box::new(status));
    }
}

impl<P: Platform, D: Disk, T> Unbrought<'_, '_, '_, P, D, T> {
    pub fn verdict(&self) -> Option<Verdict> {
        self.verdict.as_ref().map(Decided::verdict)
    }

    #[cfg(test)]
    pub(super) fn decided(&self) -> Option<Decided> {
        self.verdict.clone()
    }

    pub(super) fn attempt(&mut self) -> (Option<Decided>, Option<Box<Status>>) {
        (self.verdict.take(), self.withheld.take())
    }

    /// The parked status the bring-up built for its request to retire, `None` for every other end.
    pub fn requested(&self) -> Option<Status> {
        self.requested
    }

    /// Takes the parked status of the bring-up's request out of this end, for the settlement that keeps it only
    /// where the settled exit is still that request ([`settle`](super::incarnation::settle)).
    pub(super) fn take_requested(&mut self) -> Option<Status> {
        self.requested.take()
    }
}

/// An owner, or the bring-up that ended before it with its exit and custody. [`bring_up`]'s owner is `Live`.
pub type BringUp<'s, 'a, 'm, P, D, T> =
    Result<Owner<'s, 'a, 'm, P, D, T>, Box<Unbrought<'s, 'a, 'm, P, D, T>>>;

/// Brings `tenure` to a `Live` owner over the tenure's arena.
///
/// Each poll runs at `now_us()`, microseconds on a monotonic clock. The volume's tick, [`serve`] and [`teardown`]
/// read the same clock for every later poll of the returned owner, including an owner returned short of `Live`.
/// Paced recovery reads drain the host's recovery I/O share as ticks elapse. Every owner under one share uses the
/// same clock unit and rate. The tenure's serving clock is distinct from the attachment's physical clock.
///
/// The loop ends when the bootstrap leaves its initializing states: a completed load, a refused load or an
/// authority withdrawal. A bootstrap completes on device and authority progress as the clock advances. A caller
/// ends a stalled bring-up with [`Storage::withdraw`] on the attachment's storage, from `now_us` or from another
/// thread. Withdrawal leaves the owner in custody.
///
/// A tenure whose record names no checkpoint starts cold. A loaded volume begins replay at position 0 of the
/// storage's feed contract and reports it complete at once, so a `Live` warm tenure honors the invalidations its
/// fenced coverage and its certified suffixes carry.
///
/// # Errors
///
/// `bring_up` returns [`Exit::Fault`] when the storage's facade is already issued, or when `HostGate::admit`,
/// [`Volume::attach`], the facade, its registration, [`Owner::start`] or [`Owner::install_coverage`] refuses. A
/// refused shape, a refused attach and an issued facade return the driver and leave the storage's facade and
/// attach untouched; a refused attach also returns its `AttachError` in [`Unbrought::cause`], beside a fault text
/// that keeps the error's `Debug` form, and keeps that cause where its unused authority unwinds as it drops and
/// the exit reads [`Rerun::Unwound`].
///
/// When the bootstrap or the replay ends short of `Live`:
/// - a withdrawal that requested the flip parks as [`Exit::Retire`] at its target;
/// - `MetadataOutcome::ForeignFormat` under a standing authority whose basis is the record yields [`Exit::Fault`]
///   with [`SINGLE_REACH_FOREIGN`];
/// - `MetadataOutcome::ForeignFormat` under any other standing authority parks as [`Exit::Retire`] at the tenure's
///   `(g, owner, E)` (STORED-FORMAT-RETIRES);
///
/// When `records` is `None` and `owner.window_basis()` is `Some(Basis::Record)`, `turn_up` returns
/// `Rising::Short(Exit::Fault(NO_STORE_HANDLE.to_owned()))` before calling `owner.poll(now)`.
/// When `records.read(owner, now)` returns `Err(error)` and `error != StoreError::Unavailable`, `turn_up` returns
/// `Rising::Short(Exit::Fault(..))` whose text is the `Debug` form of `StoreClass::from(&error)`.
///
/// A turn that unwinds ends [`Rerun::Unwound`] with the owner in builds whose panics unwind; [`Volume::attach`] and
/// [`Owner::start`] take the driver by value and run outside that boundary. The start-up contains the drop of
/// the tenure's unused authority, with its serving clock, until the volume's attach takes it, as `start_up`
/// states, and the attach and the owner's start contain that drop on the paths `start_up` names for them;
/// LENT-DROPS in [`super`] lists those paths among the drops the host contains, and every other value the caller
/// lends here (the driver, the transport, the clock inside a volume on its other paths) drops without unwinding.
/// [`Unbrought::unpublished`] holds the
/// final status of HELD-LOAD or of EARLY-END if all `held.tries` hand-over attempts fail: a setup fault hands its
/// status over ahead of the first turn, and a hold over a root of an unsupported version behind the last one. A
/// bring-up that ends [`Exit::Held`] on a warm load
/// refused with cause [`LoadCause::Clock`] calls `held.sink.write` once with `clock_line` before the hand-over
/// when the owner's recovery report holds the load's `ClockReason`, and discards the call's result. A hand-over
/// that names another shard or another volume than the tenure's session gets no status of either kind and no
/// call of its sink (PAIRED-HAND-OVER).
///
/// Through `start_up`, `bring_up` returns [`Exit::Held`] at the tenure's target for a volume label other than `Labeled::Shared` when `records` is `None` or the tenure's enrollment supplies no read that names the tenure.
/// Through `turn_up`, `bring_up` returns [`Exit::Fault`] with the error's `StoreClass` as its text when a turn's due `Renewal::read` returns a `StoreError` other than `StoreError::Unavailable`.
#[expect(clippy::too_many_arguments)]
pub fn bring_up<'s, 'a, 'm, P, D, T>(
    (gate, time): (&HostGate, &time_namespace::Source<'_>),
    tenure: Tenure<'a, P, D>,
    attachment: Attachment<'s, P>,
    endpoint: Endpoint<'_, 'm, 'a, T>,
    budget: &mut EngineBudget,
    mut records: Option<&mut Renewal<'_>>,
    mut now_us: impl FnMut() -> u64,
    held: Handover<'_>,
) -> BringUp<'s, 'a, 'm, P, D, T>
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    if let Err(refused) = time_namespace::check(time) {
        return Err(outside(tenure, endpoint.transport, refused));
    }
    // PAIRED-HAND-OVER, ahead of the first turn: the start-up consumes the tenure, so its session's names are
    // held against the hand-over's here.
    let paired = held.pairs(tenure.authority.session());
    let started = start_up(
        gate,
        tenure,
        attachment,
        endpoint,
        budget,
        records.as_deref_mut(),
    );
    let mut owner = match started {
        Ok(owner) => owner,
        // A setup fault hands its final status over here, ahead of its caller's fallback and release (EARLY-END),
        // under a hand-over that names the session's shard and volume alone.
        Err(mut refused) => {
            let key = (&held.holder, held.shard, held.run);
            let last = (paired.then(|| setup_fault_status(key, &refused.exit))).flatten();
            refused.unpublished =
                last.and_then(|status| hand_over(held.status, status, held.tries).err());
            return Err(refused);
        }
    };
    // The last reading of the turn clock, which dates the recovery part of a final status.
    let mut at = 0;
    let mut progress = Progress::behind(held.recovery.started_us());
    let ended = contain(|| {
        loop {
            let now = || {
                at = now_us();
                at
            };
            match turn_up(gate, &mut owner, records.as_deref_mut(), now) {
                Rising::Initializing => {
                    if progress.due(&owner, at) {
                        let (shard, volume) = (held.shard, held.holder.volume);
                        let status = Status {
                            ended: held.ended,
                            ..Status::idle(shard, volume, held.run, Phase::Recovering)
                        };
                        if held.status.publish(status) {
                            progress.published(&owner, at);
                        }
                    }
                }
                Rising::Live => break None,
                Rising::Short(exit) => break Some(exit),
            }
        }
    });
    // A turn that unwound resumes nothing; the owner keeps every read and command until its teardown drains them.
    let exit = match ended {
        Ok(None) => return Ok(owner),
        Ok(Some(exit)) => exit,
        Err(_) => Exit::Rerun(Rerun::Unwound),
    };
    Err(ended_short(owner, exit, held, at))
}

fn outside<'s, 'a, 'm, P: Platform, D: Disk, T>(
    tenure: Tenure<'a, P, D>,
    transport: T,
    refused: time_namespace::Refused,
) -> Box<Unbrought<'s, 'a, 'm, P, D, T>> {
    let Tenure {
        authority,
        fencing,
        disk,
        arena: _,
        lineage: _,
        enrolled,
        named: unread,
    } = tenure;
    let ended = Box::new(Unbrought {
        exit: Exit::Rerun(Rerun::TimeNamespace),
        custody: Custody::Driver { disk, transport },
        unpublished: None,
        cause: Some(cause::Cause::TimeNamespace(refused)),
        requested: None,
        withheld: None,
        verdict: None,
    });
    unattached((authority, fencing, enrolled, unread), ended)
}

/// `ended_short` prepares a rise that stopped short of `Live` for its one cold fallback
/// ([`fall_back`](super::fallback::fall_back)). It takes the fallback's verdict from the owner first
/// (DECIDE-BEFORE-HAND-OVER). For a held load it then builds the final status, dated at `at`, the rise's last
/// reading of its turn clock. Under a verdict of [`Verdict::Drop`] it retains that status for the fallback;
/// otherwise it calls [`hand_over`] on `held.status` and stores any status that [`hand_over`] returns in
/// [`Unbrought::unpublished`] (HELD-LOAD). A hold with no refused load over a root of an unsupported version
/// builds its final status at `at` and hands it over the same way, under the phase the duties' publication
/// states for the owner's authority state (EARLY-END); the fallback's verdict drops no checkpoint behind such a
/// root. When the earlier status checks yield `None` and the authority withdrew for a detected suspend,
/// `suspended_status` supplies the EARLY-END status, whose entry carries the withdrawal label `suspend`. A request to retire hands nothing over: `ended_short` builds its parked status, dated at `at`, from the
/// tenure, the authority and the metadata outcome the owner in custody reads, and from the read gate's refusal
/// and the registrant judgment that the authority report of the rise's last turn held ([`turn_up`] leaves that
/// report with the owner), and returns it in
/// [`Unbrought::requested`] (REQUEST-PARK in [`recover`](mod@super::recover)). If the verdict unwinds,
/// `ended_short` returns
/// `Exit::Rerun(Rerun::Unwound)` in [`Unbrought::exit`] before building the final status.
///
/// Each of those statuses, and the line a clock refusal writes to `held.sink`, names the hand-over's shard and
/// volume. `ended_short` holds the two to the owner's session once, ahead of the verdict: under a hand-over
/// that names another shard or another volume it builds no status, hands nothing over, retains nothing and
/// writes no line, and the exit, the verdict and the custody are those of a hand-over that names the session
/// (PAIRED-HAND-OVER).
///
/// [`bring_up`] calls `ended_short` after its loop. A caller that drives [`turn_up`] directly calls `ended_short`
/// once per short rise: after the [`turn_up`] that returned [`Rising::Short`], with that exit, or after a turn
/// that unwound, with [`Rerun::Unwound`]. The caller calls `ended_short` before any further poll of `owner`.
pub(crate) fn ended_short<'s, 'a, 'm, P, D, T>(
    owner: Owner<'s, 'a, 'm, P, D, T>,
    exit: Exit,
    held: Handover<'_>,
    at: u64,
) -> Box<Unbrought<'s, 'a, 'm, P, D, T>>
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    let paired = held.pairs(owner.tenure());
    let mut owner = owner;
    // What the report of the rise's last turn held, where that turn judged the exit (`turn_up`).
    let judged = (owner.take_rise_report())
        .map_or((None, None), |report| (report.refusal, report.registrants));
    let mut unbrought = Unbrought {
        exit,
        custody: Custody::Owner(Box::new(owner)),
        unpublished: None,
        cause: None,
        requested: None,
        withheld: None,
        verdict: None,
    };
    let held_exit = matches!(unbrought.exit, Exit::Held { .. });
    if held_exit {
        match contain(|| verdict(&mut unbrought)) {
            Ok(decided) => unbrought.verdict = decided,
            Err(_) => {
                unbrought.exit = Exit::Rerun(Rerun::Unwound);
                return Box::new(unbrought);
            }
        }
    }
    let falls_back = unbrought.verdict() == Some(Verdict::Drop);
    let load = held_exit.then(|| unbrought.refused_load()).flatten();
    if paired
        && let (Exit::Held { recovery: target }, Custody::Owner(owner)) =
            (&unbrought.exit, &unbrought.custody)
        && let OpenReason::Clocked(refusal, reason, _) = owner.open_reason()
    {
        let line = clock_line(&held, *target, refusal, reason);
        // A single `write` call limits the sink to one attempt even if it reports `Interrupted`. Dropping the
        // result inside `contain` keeps a panic from an error's destructor in the same scope as a panic from `write`.
        let _ = contain(|| drop(held.sink.write(line.as_bytes())));
    }
    // Each final status of the chain below names the hand-over's shard and volume, so the chain runs only under
    // a hand-over that names the owner's session (PAIRED-HAND-OVER).
    let key = (&held.holder, held.shard, held.run);
    let built = || {
        held_load_status(key, (&unbrought.exit, load), held.recovery, at).or_else(|| {
            // Where no held load's status is built, the owner in custody of a hold states its authority and
            // its root's outcome (EARLY-END). An exit that is no hold reads nothing of the owner here.
            let (true, Custody::Owner(owner)) = (held_exit, &unbrought.custody) else {
                return None;
            };
            let risen = (owner.authority_state(), owner.volume_metadata_outcome());
            let held_back = risen.1 == MetadataOutcome::Unformatted
                && owner.volume_first_format_check().is_some();
            let withdrawn = (risen.0, owner.authority_withdrawal().map(Withdrawal::from));
            unsupported_status(key, &unbrought.exit, risen, held.recovery, at)
                .or_else(|| {
                    held_back
                        .then(|| held_back_status(key, &unbrought.exit, risen.0, held.recovery, at))
                        .flatten()
                })
                .or_else(|| suspended_status(key, &unbrought.exit, withdrawn, held.recovery, at))
        })
    };
    let last = paired.then(built).flatten();
    // A request to retire states what the owner in custody reads of its tenure and of its authority, through
    // readings that take no clock sample, before the caller's settling releases that owner, and beside them the
    // read gate's refusal and the registrant judgment as the report of the rise's last turn held them. Its entry
    // names the hand-over's shard and volume beside that tenure, so it is built only under a hand-over that names
    // the owner's session; under any other the exit and the custody stand and no request's status is built.
    unbrought.requested = match (&unbrought.exit, &unbrought.custody) {
        (Exit::Retire(_), Custody::Owner(owner)) if paired => {
            let session = owner.tenure();
            let risen = (
                (session.generation(), session.epoch()),
                owner.authority_state(),
                owner.authority_flip(),
                owner.authority_withdrawal(),
            );
            let observed = (risen, owner.volume_metadata_outcome(), judged);
            short_request_status(key, &unbrought.exit, observed, held.recovery, at)
        }
        _ => None,
    };
    if falls_back {
        unbrought.withheld = last.map(Box::new);
    } else {
        unbrought.unpublished =
            last.and_then(|status| hand_over(held.status, status, held.tries).err());
    }
    Box::new(unbrought)
}

/// Where one [`turn_up`] left a bring-up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Rising {
    /// The bootstrap is still initializing: the turn polled the owner once.
    Initializing,
    /// The owner reads `Live`.
    Live,
    /// The bring-up ended short of `Live` with this exit, and the owner is the caller's custody.
    Short(Exit),
}

#[derive(Debug)]
struct Progress {
    done: u64,
    due_us: u64,
    until_us: Option<u64>,
}

pub(super) fn progress_until(started_us: Option<u64>) -> Option<u64> {
    started_us.map(|started| started.saturating_add(PROGRESS_US))
}

impl Progress {
    fn behind(started_us: Option<u64>) -> Self {
        Self {
            done: 0,
            due_us: started_us.map_or(0, |started| started.saturating_add(STATUS_US)),
            until_us: progress_until(started_us),
        }
    }

    /// The metadata commands the device answered: those that completed, and the warm reads that ended in the NVMe status Unrecovered Read Error.
    fn answered<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
        owner: &Owner<'_, 'a, '_, P, D, T>,
    ) -> u64 {
        let report = owner.volume_report();
        report.metadata_done + report.metadata_unreadable
    }

    fn due<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        at_us: u64,
    ) -> bool {
        let renews = self.until_us.is_some_and(|until| at_us <= until);
        let loading = renews && at_us >= self.due_us && owner.readiness().initializing();
        loading && Self::answered(owner) > self.done
    }

    fn published<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        at_us: u64,
    ) {
        self.done = Self::answered(owner);
        self.due_us = at_us.saturating_add(STATUS_US);
    }
}

/// For a volume label other than `Labeled::Shared`, `turn_up` first returns `Rising::Short` with `Exit::Fault` when `records` is `None`, and with `Exit::Held` at the tenure's target when `records` holds no enrolled read that names the tenure.
///
/// A turn's one reading of `now_us` dates its renewal read and its poll. The record window that gates `Live` is
/// judged behind that poll on the authority's own clock reading ([`Owner::record_window_open`]), to which the
/// turn's sample is only the time its observation is dated at.
///
/// A turn that ends the rise short of `Live` behind its poll judges the exit on one authority report
/// (`short_of_live`) and leaves that report with the owner ([`Owner::keep_rise_report`]): `ended_short` builds the
/// entry of a request to retire from it and takes no further clock sample for the read gate's refusal.
pub(crate) fn turn_up<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    _gate: &HostGate,
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    records: Option<&mut Renewal<'_>>,
    now_us: impl FnOnce() -> u64,
) -> Rising {
    let mut records = records;
    owner.volume_guard_first_format();
    let enrolled =
        (records.as_deref()).is_some_and(|records| enrollment(records, owner.tenure()).is_some());
    let labeled = owner.volume_label() != Labeled::Shared;
    if labeled && records.is_none() {
        return Rising::Short(Exit::Fault(NO_STORE_HANDLE.to_owned()));
    }
    if labeled && !enrolled {
        return Rising::Short(Exit::Held {
            recovery: owner.tenure().target(),
        });
    }
    let waits = owner.window_basis() == Some(Basis::Record)
        && matches!(owner.readiness(), Readiness::Loaded | Readiness::Replaying);
    let mut turned = None;
    let over = |owner: &Owner<'_, 'a, '_, P, D, T>| {
        owner.window_basis() == Some(Basis::Record)
            && matches!(owner.authority_state(), State::Withdrawn | State::Closed)
    };
    if owner.readiness().initializing() || waits {
        // `Volume::format` accepts only the `Unformatted` phase, so a refused format ends the bootstrap short of
        // `Live` and an accepted one formats once.
        let mut refused = false;
        if owner.volume_metadata_outcome() == MetadataOutcome::Unformatted {
            match labeled_format(owner, records.as_deref_mut()) {
                Formatted::Accepted => {}
                Formatted::Refused => refused = true,
                Formatted::Held(exit) => return Rising::Short(exit),
            }
        }
        if !refused {
            let now = now_us();
            turned = Some(now);
            match records.as_deref_mut() {
                Some(records) => {
                    let read = records.due(owner, now).then(|| records.read(owner, now));
                    if let Some(Err(error)) = read
                        && error != StoreError::Unavailable
                    {
                        let class = crate::failover::report::StoreClass::from(&error);
                        return Rising::Short(Exit::Fault(format!("{class:?}")));
                    }
                }
                None if owner.window_basis() == Some(Basis::Record) => {
                    return Rising::Short(Exit::Fault(NO_STORE_HANDLE.to_owned()));
                }
                None => {}
            }
            owner.poll(now);
            // The bring-up ends on the turn that observes a withdrawn or closed record-basis authority, even while
            // the bootstrap is initializing.
            if owner.readiness().initializing() && !over(owner) {
                return Rising::Initializing;
            }
        }
    }
    let record = owner.window_basis() == Some(Basis::Record);
    let closed = |owner: &mut Owner<'_, 'a, '_, P, D, T>| {
        record && !turned.is_some_and(|now| owner.record_window_open(now))
    };
    let ended = matches!(owner.authority_state(), State::Withdrawn | State::Closed);
    if !ended && owner.readiness() == Readiness::Loaded {
        // A loaded record-basis owner can reach `Live` only while its record window is open.
        if closed(owner) {
            return Rising::Initializing;
        }
        #[cfg(test)]
        let behind = planted(Plant::CommitBehindLive);
        #[cfg(not(test))]
        let behind = false;
        if !behind {
            match commit_label(owner, records.as_deref_mut()) {
                Ok(true) if closed(owner) => return Rising::Initializing,
                Ok(_) => {}
                Err(exit) => return Rising::Short(exit),
            }
        }
        // A load that restored no binding reaches `Live` here; one that restored bindings reaches `Replaying`.
        let feed = owner.storage().feed_contract();
        let read = (records.as_deref()).and_then(|records| enrollment(records, owner.tenure()));
        let replay = match read {
            Some(read) => owner.begin_replay_under(read, feed, 0),
            None => owner.begin_replay(feed, 0),
        };
        if replay == Ok(Readiness::Replaying) {
            if closed(owner) {
                return Rising::Initializing;
            }
            let _ = owner.complete_replay();
        }
        if behind {
            let _ = commit_label(owner, records);
        }
    } else if !ended && record && owner.readiness() == Readiness::Replaying {
        if closed(owner) {
            return Rising::Initializing;
        }
        let _ = owner.complete_replay();
    }
    match owner.readiness() {
        Readiness::Live => Rising::Live,
        _ => {
            let report = owner.authority_report();
            let exit = short_of_live(
                &report,
                owner.volume_metadata_outcome(),
                owner.tenure().target(),
            );
            // The report this turn judged its exit on stays with the owner: `ended_short` takes the read gate's
            // refusal and the registrant judgment of a request's entry from it, and samples no clock for them.
            owner.keep_rise_report(report);
            let cleared = owner.volume_zeroed() && matches!(exit, Exit::Held { .. });
            Rising::Short(if cleared {
                Exit::Rerun(Rerun::Cleared)
            } else {
                exit
            })
        }
    }
}

const NO_STORE_HANDLE: &str = "renewal: a record-basis tenure with no store handle";

/// When an enrollment exists, `labeled_format` binds the pending label and the volume format to the same
/// `FormatId`: it writes the label pending first and formats only behind the write's acknowledgment. A refused or
/// unanswered write returns [`Exit::Held`] at the tenure before any device write.
fn labeled_format<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    records: Option<&mut Renewal<'_>>,
) -> Formatted {
    let formatted = |result: Result<(), MetadataOutcome>| match result {
        Ok(()) => Formatted::Accepted,
        Err(_) => Formatted::Refused,
    };
    if owner.volume_first_format_held().is_some() {
        return Formatted::Refused;
    }
    if owner.volume_label() == Labeled::Shared {
        return formatted(owner.format());
    }
    let target = owner.tenure().target();
    let held = Formatted::Held(Exit::Held { recovery: target });
    let Some(records) = records.filter(|records| enrollment(records, owner.tenure()).is_some())
    else {
        return held;
    };
    let Ok(id) = nonce_from(os_entropy) else {
        owner.format_undrawn();
        return Formatted::Refused;
    };
    if records
        .write_label(owner.tenure(), FormatId(id), LabelState::Pending)
        .is_err()
    {
        return held;
    }
    #[cfg(test)]
    if planted(Plant::FormatDrawsItsOwnId) {
        return formatted(owner.format_from(os_entropy));
    }
    match records.enrolled() {
        Some(read) => formatted(owner.format_under(read)),
        None => held,
    }
}

/// `commit_label` commits a pending label before `Live` when `owner.volume_format_id()` matches the label's ID.
/// `commit_label` returns [`Exit::Held`] at `owner.tenure().target()` if `owner.volume_format_id() != Some(id)` for
/// the pending label or `write_label` returns an error.
fn commit_label<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    records: Option<&mut Renewal<'_>>,
) -> Result<bool, Exit> {
    let target = owner.tenure().target();
    let held = Exit::Held { recovery: target };
    match owner.volume_label() {
        Labeled::Shared | Labeled::Committed(_) => return Ok(false),
        Labeled::Unlabeled | Labeled::Pending(_) => {}
    }
    let Some(records) = records else {
        return Err(held);
    };
    let Some(Label { state, id }) =
        enrollment(records, owner.tenure()).and_then(|read| read.value().label)
    else {
        return Err(held);
    };
    if owner.volume_format_id() != Some(id) {
        return Err(held);
    }
    match state {
        LabelState::Committed => Ok(false),
        LabelState::Pending => records
            .write_label(owner.tenure(), id, LabelState::Committed)
            .map(|_| true)
            .map_err(|_| held),
    }
}

enum Formatted {
    Accepted,
    Refused,
    Held(Exit),
}

/// `enrollment` requires the enrolled record to match `tenure` on shard, `(g, owner, E)`, and active volume, for
/// every `sent_at` value.
fn enrollment<'r>(
    records: &'r Renewal<'_>,
    tenure: &crate::storage::Session,
) -> Option<&'r Read<ShardRecord>> {
    records.enrolled().filter(|read| read.names_tenure(tenure))
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    FormatDrawsItsOwnId,
    CommitBehindLive,
}

#[cfg(test)]
thread_local! {
    pub(crate) static PLANT: std::cell::Cell<Option<Plant>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn planted(plant: Plant) -> bool {
    PLANT.with(std::cell::Cell::get) == Some(plant)
}

fn short_of_live(authority: &AuthorityReport, metadata: MetadataOutcome, target: Target) -> Exit {
    let stands = !matches!(authority.state, State::Withdrawn | State::Closed);
    let single_reach = authority.basis == Some(crate::storage::Basis::Record);
    let foreign = matches!(metadata, MetadataOutcome::ForeignFormat { .. });
    let replaced = matches!(
        metadata,
        MetadataOutcome::OtherDevice | MetadataOutcome::BlankDevice
    );
    match authority.flip {
        Some(flip) if authority.state == State::Withdrawn => Exit::Retire(flip),
        _ if stands && foreign && single_reach => Exit::Fault(SINGLE_REACH_FOREIGN.to_owned()),
        _ if stands && foreign => Exit::Retire(target),
        _ if stands && replaced => Exit::Refused(Refusal::Device {
            outcome: metadata,
            tenure: target,
        }),
        _ => Exit::Held { recovery: target },
    }
}

/// The microseconds a stop leaves the driver running for the terminals of the commands its volume still holds
/// (STOP-TAKES-TERMINALS).
///
/// A controller that is disabled with writes open has answered its next attach late on an `io2` volume, and one
/// disabled with none open has not, so a stop first lets its open commands end. The 48 writes an owner holds
/// open at the most end in 1.5 milliseconds at 32,000 operations a second, and the longest stall read on a volume
/// at its host's limit is 289 milliseconds; the bound stands above both. A volume that answers nothing for the
/// whole bound is stopped with its commands open.
///
/// The bound is on the ask of the driver's stop: a close asks it at most this long behind the volume's first
/// close that waited, on the platform's monotonic clock (`Volume::close_for_terminals`). The teardown behind
/// that ask, the driver's quiesce and the delivery of the terminals it leaves, takes its own time inside the
/// drain's bound, which holds as it did.
pub const STOP_WAIT_US: u64 = 500_000;

pub const SINGLE_REACH_FOREIGN: &str =
    "serve: a single-reach tenure found a foreign format and requests no flip";

/// Returns the owner unpolled; [`turn_up`]
/// judges an end short of `Live` by the `(g, owner, E)` of the owner's tenure. A storage whose facade is already
/// issued refuses before the attach, and a refused attach leaves the storage's facade unissued.
///
/// # Errors
///
/// [`Exit::Fault`] with the custody that holds the driver, as [`bring_up`] states for its setup steps. A start-up
/// refused ahead of the attach, for a facade already issued or a refused attach shape, or by the attach ahead of
/// its claim of the storage, drops the tenure's unused authority inside an unwind boundary behind that end: a
/// drop that unwinds there ends [`Rerun::Unwound`] with the same custody and, as the cause
/// ([`Unbrought::cause`]), the attach's typed error or else the fault. An unwind of the driver's code inside the
/// attach shape's check, or of the driver's or the clock's code inside the attach ahead of its claim, is no
/// refusal: it leaves the start-up with its own payload, behind the drop of the tenure's unused authority inside
/// an unwind boundary, and past the driver, in this frame or in the attach's, and the transport and the nonce
/// fill in this frame, which LENT-DROPS in [`super`] holds to a drop that does not unwind. Behind its claim the
/// attach drops the authority itself, inside a boundary of its own, where its command table's build refuses or
/// unwinds, and a drop that unwinds there changes neither end ([`Volume::attach_lent`]). An unwind of the
/// transport's ring read or of the nonce fill inside the owner's start leaves the start-up with its own payload
/// behind the drop of the bundle, with the volume that took the authority, inside a boundary of that start
/// ([`Owner::start`]). On every other path the serving clock drops inside its volume's authority, under the same
/// rule. For a volume label other than `Labeled::Shared`, `start_up` returns `Exit::Held` at the tenure's target
/// before any device write if `records` is `None` or the tenure's enrollment supplies no read naming the tenure.
pub(crate) fn start_up<'s, 'a, 'm, P, D, T>(
    gate: &HostGate,
    tenure: Tenure<'a, P, D>,
    attachment: Attachment<'s, P>,
    endpoint: Endpoint<'_, 'm, 'a, T>,
    budget: &mut EngineBudget,
    records: Option<&mut Renewal<'_>>,
) -> BringUp<'s, 'a, 'm, P, D, T>
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    start_up_with_nonce(
        gate,
        tenure,
        attachment,
        endpoint,
        (budget, records),
        os_entropy,
    )
}

/// [`start_up`] with the owner's boot nonce filled by `nonce` where `start_up` reads the operating system's entropy,
/// as [`Owner::start_with_nonce`] states. [`bring_up`] starts through `start_up`; a simulation passes a fill that
/// is a function of its run.
///
/// # Errors
///
/// As [`start_up`].
pub(crate) fn start_up_with_nonce<'s, 'a, 'm, P, D, T>(
    gate: &HostGate,
    tenure: Tenure<'a, P, D>,
    attachment: Attachment<'s, P>,
    endpoint: Endpoint<'_, 'm, 'a, T>,
    (budget, records): (&mut EngineBudget, Option<&mut Renewal<'_>>),
    nonce: impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError>,
) -> BringUp<'s, 'a, 'm, P, D, T>
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    let Tenure {
        authority,
        fencing,
        disk,
        arena,
        lineage: _,
        enrolled,
        named,
    } = tenure;
    let Attachment {
        storage,
        clock,
        depth,
        grant,
        tick,
    } = attachment;
    let Endpoint {
        config,
        keys,
        transport,
        receive,
        body_check_cpus,
    } = endpoint;
    let fault = |text: String, custody| {
        Box::new(Unbrought {
            exit: Exit::Fault(text),
            custody,
            unpublished: None,
            cause: None,
            requested: None,
            withheld: None,
            verdict: None,
        })
    };
    let enrollment =
        enrolled.filter(|enrollment| enrollment.read().names_tenure(authority.session()));
    let unproven =
        authority.label() != Labeled::Shared && (records.is_none() || enrollment.is_none());
    if unproven {
        if let Some(records) = records {
            records.enroll(None);
        }
        let held = Box::new(Unbrought {
            exit: Exit::Held {
                recovery: authority.session().target(),
            },
            custody: Custody::Driver { disk, transport },
            unpublished: None,
            cause: None,
            requested: None,
            withheld: None,
            verdict: None,
        });
        return Err(unattached((authority, fencing, enrollment, named), held));
    }
    let enrolled = enrollment;
    if storage.is_issued() {
        let refused = fault(
            "storage: the facade is already issued".to_owned(),
            Custody::Driver { disk, transport },
        );
        return Err(unattached((authority, fencing, enrolled, named), refused));
    }
    // The shape check reads the driver, whose code may unwind through it. The authority would then drop in this
    // frame as that unwind passes it, with the serving clock it holds, where a drop that unwinds is a second
    // panic and aborts the process. So the unwind is caught with its payload kept, what the tenure held beside
    // its driver drops once inside an unwind boundary, and the same payload resumes: an unwind of the check is
    // no refusal of the shape.
    let admitted = match catch_unwind(AssertUnwindSafe(|| {
        gate.admit(storage, arena, &disk, depth, &grant)
    })) {
        Ok(admitted) => admitted,
        Err(payload) => {
            let _ = contain(move || drop((authority, fencing, enrolled, named)));
            resume_unwind(payload)
        }
    };
    // The counts the attach holds the volume to: the storage's own, or those of the gate's shape, which stand
    // under them where the driver keeps fewer commands than the start asked. The owner's configuration takes
    // the same lower counts in the place of the plan's.
    let shape_words = |refused| format!("attach shape: {refused:?}");
    let counted = admitted.map_err(shape_words).and_then(|shaped| {
        let Some(shaped) = shaped else {
            return Ok((None, Counts::of(storage, depth), (config, tick)));
        };
        let counts = Counts::under(storage, &shaped.shape).map_err(shape_words)?;
        let kept = shaped.shape.table_depth;
        let lowered = match kept < depth {
            true => {
                let clients = keys.principals.len();
                let config = super::plan::lowered(config, &shaped, clients).map_err(|words| {
                    format!(
                        "the driver keeps {kept} of the {depth} commands the plan asked: {words}"
                    )
                })?;
                (config, super::plan::lowered_tick(tick, &shaped))
            }
            false => (config, tick),
        };
        Ok((Some(shaped), counts, lowered))
    });
    let (shaped, counts, (config, tick)) = match counted {
        Ok(counted) => counted,
        Err(words) => {
            let refused = fault(words, Custody::Driver { disk, transport });
            return Err(unattached((authority, fencing, enrolled, named), refused));
        }
    };
    // The attach reads the driver and the clock too, ahead of its claim of the storage, and takes the authority
    // out of `lent` only at that claim. A refusal ahead of it and an unwind ahead of it therefore both leave the
    // authority here: the refusal ends through `unattached` with its typed cause, and the unwind is caught as the
    // shape check's is. Behind the claim the attach disposes of the authority itself.
    let mut lent = Some(authority);
    let attached = catch_unwind(AssertUnwindSafe(|| {
        let peers = u16::try_from(keys.principals.len()).unwrap_or(0);
        let get_bytes = shaped.and_then(|shaped| shaped.get_bytes);
        let later = Volume::shape_ahead(storage, arena, &disk, counts.depth())
            .map(|shape| crate::storage::ReadShape { get_bytes, ..shape })
            .and_then(|shape| Owner::<P, D, T>::charges_over(&config, storage, &shape, peers))
            .and_then(|charges| charges.total());
        let later = later.unwrap_or(0).saturating_add(budget.later());
        let budget = (&mut *budget, later);
        Volume::attach_lent(
            storage, arena, disk, clock, &mut lent, &counts, tick, budget,
        )
    }));
    let mut volume = match attached {
        Ok(Ok(volume)) => volume,
        Ok(Err((error, disk))) => {
            let mut refused = fault(
                format!("volume attach: {error:?}"),
                Custody::Driver { disk, transport },
            );
            refused.cause = Some(cause::Cause::Open(OpenReason::Attach(error)));
            return Err(unattached((lent, fencing, enrolled, named), refused));
        }
        Err(payload) => {
            let _ = contain(move || drop((lent, fencing, enrolled, named)));
            resume_unwind(payload)
        }
    };
    // The derived shape's open writes bound the volume from its first write on: no fill is admitted ahead of
    // the owner's start below.
    if let Some(shaped) = shaped {
        volume.bound_open_writes(shaped.open_writes);
        volume.bound_gets(shaped.get_bytes);
        volume.bound_journal_run(grant.states_rates());
    }
    volume.take_terminals_at_close(STOP_WAIT_US);
    let issued = storage
        .issue_cache()
        .map_err(|error| format!("{error:?}"))
        .and_then(|cache| match cache.register() {
            Ok(registration) => Ok((cache, registration)),
            Err(error) => Err(format!("{error:?}")),
        });
    let (cache, registration) = match issued {
        Ok(issued) => issued,
        Err(error) => {
            return Err(fault(
                format!("storage: {error}"),
                Custody::Volume {
                    volume: Box::new(volume),
                    transport,
                },
            ));
        }
    };
    let bundle = Bundle {
        cache,
        registration,
        volume,
    };
    let started = Owner::start_with_nonce(config, bundle, keys, transport, receive, budget, nonce);
    let mut owner = match started {
        Ok(owner) => owner,
        Err(refused) => {
            let refused = *refused;
            return Err(fault(
                format!("owner start: {:?}", refused.error),
                Custody::Volume {
                    volume: Box::new(refused.bundle.volume),
                    transport: refused.transport,
                },
            ));
        }
    };
    if !body_check_cpus.is_empty()
        && let Err(error) = owner.check_bodies_on(&body_check_cpus, budget)
    {
        return Err(fault(
            format!("body checks: {error}"),
            Custody::Owner(Box::new(owner)),
        ));
    }
    if owner.install_coverage(fencing).is_err() {
        return Err(fault(
            "coverage: the owner refused the tenure's fencing".to_owned(),
            Custody::Owner(Box::new(owner)),
        ));
    }
    if let Some(records) = records {
        records.enroll(enrolled);
    }
    *owner.warm_read(&Keeper(())) = named;
    Ok(owner)
}

/// The end `refused` of a start-up that was refused ahead of the volume's attach or by it, behind the drop of
/// `unused`, what the tenure held beside its driver: the authority with its serving clock, the fencing and the
/// reads. No volume took the authority there, so it drops here, inside an unwind boundary, with the custody
/// outside it: the driver reaches the caller's stop whatever that drop does (an incarnation ends through one
/// exit). A drop that unwinds changes the end's exit to [`Rerun::Unwound`] and nothing else of it: the cause it
/// carried stays, the attach's typed error of a refused attach, and an end that carried none keeps the fault it
/// had as the refused open's cause.
fn unattached<'s, 'a, 'm, P: Platform, D: Disk, T, U>(
    unused: U,
    mut refused: Box<Unbrought<'s, 'a, 'm, P, D, T>>,
) -> Box<Unbrought<'s, 'a, 'm, P, D, T>> {
    if contain(move || drop(unused)).is_err() {
        let fault = std::mem::replace(&mut refused.exit, Exit::Rerun(Rerun::Unwound));
        refused.cause.get_or_insert(cause::Cause::Exit(fault));
    }
    refused
}

/// What [`teardown`] returns: the shut-down owner's parts, or the owner and its blockers when [`Owner::shutdown`]
/// refused, with every custody kept. A refusal follows a drain that outlasted the caller's patience, a close, a
/// clock read or a teardown poll that unwound with a blocker left, or a volume whose release refused. The caller
/// keeps a returned owner, and may pass it to [`teardown`] again; it neither detaches nor waits device-free while
/// it holds one.
pub type Teardown<'s, 'a, 'm, P, D, T> =
    Result<Shutdown<'s, P, D, T>, Box<(Owner<'s, 'a, 'm, P, D, T>, Blockers)>>;

/// How one serving tenure ended. An [`Exit`] is the caller's to act on only in [`Served::Ended`], beside the
/// shut-down owner's parts.
pub enum Served<'s, 'a, 'm, P: Platform, D: Disk, T> {
    /// The tenure ended through `exit` and the owner shut down. Under `Quiesced::AllReturned` the caller still
    /// proves the controller stopped with the returned driver.
    Ended {
        exit: Exit,
        shutdown: Box<Shutdown<'s, P, D, T>>,
    },
    /// The owner refused to shut down, and `kept` holds it with its blockers and every custody. `ending` is the
    /// exit the tenure takes once a [`teardown`] of that owner returns its parts; until then the process neither
    /// parks nor ends on it.
    Kept {
        ending: Exit,
        kept: Box<(Owner<'s, 'a, 'm, P, D, T>, Blockers)>,
    },
}

/// Serves `owner`, the `Live` owner that [`bring_up`] returned with its tenure's coverage fencing installed.
/// Each turn reads `now()`, polls the owner at that time, runs `duties` on it at that time, the caller's per-turn
/// work such as the record view, and reads `stop` once. The tenure ends at the first turn whose `duties` call
/// returns an exit or whose state [`ended`] names one, the exit from [`ended`] taking precedence, or at the first
/// turn that reads `stop` set ([`Exit::Stopped`]). A turn in which the clock, the poll, the
/// duties, the record write or the exit reading unwinds ends it with [`Rerun::Unwound`], in a build whose panics
/// unwind. [`teardown`] follows every exit, with `patience_us` as its drain bound.
///
/// The caller owes four things `serve` cannot check. `now` returns microseconds, nondecreasing, on the one
/// timeline that [`bring_up`], `serve` and [`teardown`] share, the timeline of [`Owner::poll`]: the owner's
/// suspend-inclusive elapsed clock, on which a planned exit's deadline counts time the host spent suspended. A turn passes its one sample to the poll and the duties, and `serve` reads `now` nowhere else inside a turn. A decision
/// the duties take on that sample reads the turn's start time and can come one turn late. A decision that must be no
/// older than its own step, a bound or a stamp a deadline counts from, reads the clock again where the caller's
/// `duties` share the clock with the loop, as an incarnation's do, which pass it to
/// [`Duties::turn_reading`](super::Duties::turn_reading).
/// `duties` runs on the owner's thread inside the turn, so it does bounded work that never blocks: a
/// record view enters as the result a store lane already holds. `duties` leaves the close to the teardown and ends
/// a tenure by returning an exit or through `stop`, except that a planned transfer's duties close the owner in their withdrawal turn; while
/// the submitted transfer is outstanding the loop polls the closed owner and reads `stop`, so the tenure ends at the
/// first exit the duties or [`ended`] return, or [`Exit::Stopped`] at a stop request.
/// `record` is written on the owner's thread too, so the caller passes a sink that never blocks, in its call and
/// in the drop of what it answers, a bounded buffer or a handoff it drains on another thread; a sink that blocks
/// stalls the polls, the stop read and the teardown for that write. `serve` drops the sink's answer on that
/// thread, and the payload of an unwind of the call or of that drop where its boundary catches one: a drop that
/// waits stalls them the same way, and `serve` ends no such wait. A sink that reaches a descriptor of the
/// process also needs `SIGXFSZ`, `SIGPIPE` and `SIGTTOU` ignored for the process, or blocked on each thread that
/// writes to it and left blocked for the thread's life. The default action of `SIGXFSZ` and of `SIGPIPE` ends
/// the process with its custody held, and an unblock delivers the signal a refused write left pending.
/// `SIGTTOU` answers a background job's write to its controlling terminal while the terminal's `TOSTOP` is set,
/// unless the job's process group is orphaned, and its default action stops the whole process, the owner's
/// thread with the thread that wrote, until it is continued.
///
/// Once the recovery report's first-safe-hit span has closed, `serve` makes one attempt to write one
/// [`recovery_line`] to `record`, on the turn that closed the span even when that turn's duties unwound. The
/// attempt is one `write` call that carries the whole line with its line feed. A write
/// error is neither retried nor reported, and a sink that takes a part of the line is offered the rest no second
/// time, so the sink may hold a partial line; a tenure that ends before its first safe hit writes no line.
///
/// After the last serving turn and before teardown, `serve` makes one attempt to write the tenure's
/// [`refusal_line`] to `record` if any refusal count is nonzero, in one `write` call.
pub fn serve<'s, 'a, 'm, P, D, T>(
    gate: &HostGate,
    mut owner: Owner<'s, 'a, 'm, P, D, T>,
    stop: &AtomicBool,
    mut now: impl FnMut() -> u64,
    mut duties: impl FnMut(&mut Owner<'s, 'a, 'm, P, D, T>, u64) -> Option<Exit>,
    record: &mut dyn std::io::Write,
    patience_us: u64,
) -> Served<'s, 'a, 'm, P, D, T>
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    let mut recorded = false;
    let mut held = owner.holds_fills();
    // One unwind boundary holds every turn, so a turn that unwinds ends the loop, and a turn that completes
    // crosses no boundary of its own.
    let turns = contain(|| {
        loop {
            let at = now();
            let unwritten = !recorded;
            let line = (&mut recorded, &mut *record);
            if let Some(exit) = turn(gate, &mut owner, stop, at, &mut duties, line) {
                break exit;
            }
            if held || (unwritten && recorded) {
                let holds = owner.holds_fills();
                if held && !holds {
                    fills_open(&owner, at, &mut *record);
                }
                held = holds;
            }
        }
    });
    let exit = turns.unwrap_or_else(|_| unwound(&owner, (&mut recorded, &mut *record)));
    let _ = contain(|| refusals(&owner, &mut *record));
    match teardown(gate, owner, now, patience_us) {
        Ok(shutdown) => Served::Ended {
            exit: stopped_whole(exit, shutdown.tail),
            shutdown: Box::new(shutdown),
        },
        Err(kept) => Served::Kept { ending: exit, kept },
    }
}

/// A stopped tenure with pending journal records, or with answered fills that no record names, reports
/// `{TAIL_LEFT} {left}`, where `left` is the count of both at shutdown.
pub const TAIL_LEFT: &str = "journal: the next start can miss this stop's last changes, at most";

/// A stopped tenure whose pending record count is unknown reports these words.
pub const TAIL_UNREAD: &str =
    "journal: the next start can miss this stop's last changes, and no count of them was read";

fn stopped_whole(exit: Exit, tail: Tail) -> Exit {
    match (exit, tail) {
        (Exit::Stopped, Tail::Records(0)) => Exit::Stopped,
        (Exit::Stopped, Tail::Records(left)) => Exit::Fault(format!("{TAIL_LEFT} {left}")),
        (Exit::Stopped, Tail::Unread) => Exit::Fault(TAIL_UNREAD.to_owned()),
        (exit, _) => exit,
    }
}

/// One serving turn of `owner` at `at`, the body of [`serve`]'s loop. The turn polls the owner, runs `duties` on
/// it, makes the tenure's one attempt at its [`recovery_line`] once the line exists, and returns the exit that ends
/// the tenure, if any: the exit [`ended`] names for the owner's state, ahead of the exit `duties` returned, or
/// [`Exit::Stopped`] when `stop` reads set. `recorded` is the tenure's: false at its first turn, and set by the turn
/// that writes the line.
///
/// `owner` is a `Live` owner with its tenure's coverage installed, as [`bring_up`] returns it and as a rise
/// stepped through `turn_up` leaves it: a serving turn advances no bring-up. A turn latches no exit: a later
/// turn polls and runs the duties again and may return `None` or another exit, so the caller acts on the first
/// exit and calls no turn behind it.
///
/// A caller that steps turns itself owes what [`serve`] owes for `at`, `duties` and `record`, contains a turn's
/// unwind as `serve` does, and tears the owner down behind the first exit. It keeps that exit while a
/// [`teardown`] hands the owner back with its blockers, as [`Served::Kept`] states: the process neither parks nor
/// ends on the exit until a teardown returns the owner's parts. Behind a turn that unwound it calls
/// [`unwound`], which makes the readings `serve` makes before its teardown and returns the tenure's exit.
///
/// The turn inlines into its caller, so the serving loop holds no call of it.
#[inline(always)]
#[must_use = "the exit ends the tenure: the caller acts on the first one and calls no turn behind it"]
pub fn turn<'s, 'a, 'm, P, D, T>(
    _gate: &HostGate,
    owner: &mut Owner<'s, 'a, 'm, P, D, T>,
    stop: &AtomicBool,
    at: u64,
    duties: &mut impl FnMut(&mut Owner<'s, 'a, 'm, P, D, T>, u64) -> Option<Exit>,
    (recorded, record): (&mut bool, &mut (dyn std::io::Write + '_)),
) -> Option<Exit>
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    owner.poll(at);
    let duty = duties(owner, at);
    if !*recorded {
        record_line(owner, recorded, record);
    }
    if let Some(exit) = ended(owner).or(duty) {
        return Some(exit);
    }
    if stop.load(Ordering::Acquire) {
        return Some(Exit::Stopped);
    }
    None
}

/// The readings behind a serving turn that unwound, and the exit that ends its tenure, [`Rerun::Unwound`]:
/// [`serve`] calls this behind its unwind boundary, and a caller that steps [`turn`] itself calls it behind a
/// turn whose unwind it contained, ahead of its teardown. The turn that unwound takes the readings a completed
/// turn takes: the tenure's one attempt at its [`recovery_line`], for a span that turn's poll closed and no turn
/// wrote, and then the volume's loss ([`Owner::lost`]), whose first reading of a lost volume withdraws the
/// storage's readiness. The loss is read for a poisoned owner too, where [`ended`] returns ahead of it: a poll
/// that unwound ahead of the volume's tick leaves a device that was lost since the turn before unread. Each
/// reading has an unwind boundary of its own, so a sink that unwinds under the line keeps the loss's reading.
/// `recorded` is the flag the tenure's turns took, so the line is attempted once for the tenure.
#[must_use = "the exit ends the tenure whose turn unwound"]
pub fn unwound<'a, P, D, T>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
    (recorded, record): (&mut bool, &mut (dyn std::io::Write + '_)),
) -> Exit
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    if !*recorded {
        let _ = contain(|| record_line(owner, recorded, record));
    }
    // The loss reading, whatever ended the turn: [`ended`] returns for a poisoned owner ahead of it, and a poll
    // that unwound ahead of the volume's tick poisons the owner with a lost device unread.
    let _ = contain(|| owner.lost());
    Exit::Rerun(Rerun::Unwound)
}

/// Writes `owner`'s [`recovery_line`] to `record` once the line exists. It sets `recorded` before the write, so a
/// write that unwinds is still the tenure's one attempt, and offers the line in one `write` call, so a sink that
/// answers `Interrupted` or takes a part of the line is offered it no second time. It inlines into the serving
/// loop, where a turn before the first safe hit costs the one read [`recovery_line`] starts with.
#[inline(always)]
fn record_line<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
    recorded: &mut bool,
    record: &mut dyn std::io::Write,
) {
    if let Some(mut line) = recovery_line(owner) {
        *recorded = true;
        line.push('\n');
        // The line is an operator record; a sink that refuses it changes no serving decision. `writeln!` would
        // go through `write_all`, which offers the line again for as long as the sink answers `Interrupted`.
        let _ = record.write(line.as_bytes());
    }
}

#[cold]
fn fills_open<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
    at: u64,
    record: &mut dyn std::io::Write,
) {
    let (generation, epoch) = owner.authority_report().tenure;
    let (g, a) = (generation.get(), epoch.get());
    let line = format!("fills-open g {g} a {a} at {at}\n");
    let _ = record.write(line.as_bytes());
}

/// The exit a serving turn shows, if any. The rows apply in order:
///
/// - an owner that an earlier unwound turn poisoned reruns ([`Rerun::Poisoned`]);
/// - a volume that lost its device, as a `ControllerEvent` leaves it at its next refused submit, reruns
///   ([`Rerun::ControllerEvent`]);
/// - an owner whose own receive returned its transport closed reruns ([`Rerun::PortClosed`]). The row stands
///   behind the two above, so a turn that shows a closed transport beside a poisoned owner or a lost device ends
///   as that row's rerun. It stands ahead of every row below of a withdrawn or closed authority. An owner whose
///   admission is closed makes no receive ([`Owner::transport_closed`]), so a tenure whose owner closed before
///   its port did takes those rows: a planned transfer of an earlier turn ends by its own;
/// - a volume whose metadata ended `MetadataFailed` reruns under a standing authority ([`Rerun::Metadata`]);
/// - a planned transfer the owner's driver has outstanding ([`Handoff::Outstanding`]) keeps the withdrawn tenure
///   polling with no exit, and an acknowledged one ([`Handoff::Committed`]) ends it [`Exit::Stopped`], ahead of the
///   successor row below, which its committed record raises;
/// - a withdrawn or closed authority one of whose causes named a later tenure of the shard ends [`Exit::Deposed`],
///   whatever its first cause was and ahead of a flip request it holds, so the exit carries no retirement request
///   (ROLE-BOUND). A later shard record, a store write refused for a later tenure and a page fence that is an
///   activated session each name one;
/// - a page fence that is no activated session names no tenure and leaves the rows below to the authority's other
///   causes. A tenure it withdrew requests no flip and reruns ([`Rerun::Withdrawn`]);
/// - otherwise a withdrawal that requested the flip parks as [`Exit::Retire`];
/// - a withdrawal under a recorded holder of another host (`Cause::RecordedHolder`) or with nobody holding
///   (`Cause::Unheld`) keeps the tenure withdrawn and polling while the authority is open, and a closed authority
///   under a recorded holder reruns ([`Rerun::RecordedHolder`]);
/// - a withdrawal over a lapsed deferral's unverified registrant (`Cause::Unverified`, LAPSE-UNVERIFIED) keeps the
///   tenure withdrawn and polling while the authority is open, until an owner poll reads a shard record naming the
///   tenure beside a volume record that admits every deferred pair, as an enrolled pair or a pair under an ended
///   attach's key, or beside a conclusive Report that lists none of the deferred pairs still pending once the
///   poll's volume record, if it read one, drops the pairs it admits ([`Owner::lapse_verified`]). The poll takes
///   that Report only when its reads were sent at or after the Report's submission and less than one serving window
///   past it, and only when the Report was submitted after the last Report the lapse judged and after every later
///   conclusive Report that listed a deferred pair. The tenure then reruns ([`Rerun::Withdrawn`]), as it does once
///   closed. The poll's `Retire` verdict ends it through the rows above, and so does a `Deposed` verdict when a
///   cause named a later tenure. Under this row and the row before it, a `Deposed` verdict with no later tenure
///   named finds no exit here, and the tenure's duties rerun it ([`Rerun::Withdrawn`]);
/// - a withdrawal for a planned exit (`Cause::Planned`), open or closed, reruns ([`Rerun::Planned`]);
/// - `ended` returns [`Exit::Fault`] for a `Cause::HolderVolume` withdrawal, for a holder of another volume;
///
/// `ended` inlines into its caller.
#[inline(always)]
pub fn ended<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
) -> Option<Exit> {
    if owner.poisoned() {
        return Some(Exit::Rerun(Rerun::Poisoned));
    }
    if owner.lost() {
        return Some(Exit::Rerun(Rerun::ControllerEvent));
    }
    if owner.transport_closed() {
        return Some(Exit::Rerun(Rerun::PortClosed));
    }
    match owner.authority_state() {
        State::PreBoundary | State::Recovering | State::Serving => {
            let failed = matches!(
                owner.volume_metadata_outcome(),
                MetadataOutcome::MetadataFailed
            );
            failed.then_some(Exit::Rerun(Rerun::Metadata))
        }
        State::Withdrawn => withdrawn(owner, true),
        State::Closed => withdrawn(owner, false),
    }
}

/// The rows of [`ended`] for an authority that withdrew: `open` while it is withdrawn, and false once it closed.
#[cold]
fn withdrawn<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
    open: bool,
) -> Option<Exit> {
    match owner.transfer() {
        Some(Handoff::Outstanding { .. }) => return None,
        Some(Handoff::Committed) => return Some(Exit::Stopped),
        None => {}
    }
    if owner.has_successor() {
        return Some(Exit::Deposed);
    }
    if let Some(target) = owner.authority_flip() {
        return Some(Exit::Retire(target));
    }
    match owner.authority_withdrawal() {
        Some(Cause::Unheld | Cause::RecordedHolder) if open => None,
        Some(Cause::Unverified) if open && !owner.lapse_verified() => None,
        Some(Cause::RecordedHolder) => Some(Exit::Rerun(Rerun::RecordedHolder)),
        Some(Cause::Planned) => Some(Exit::Rerun(Rerun::Planned)),
        Some(Cause::HolderVolume) => Some(Exit::Fault(super::duties::MISBOUND.to_owned())),
        _ => Some(Exit::Rerun(Rerun::Withdrawn)),
    }
}

/// Closes `owner` at `now()`, polls it until [`Owner::blockers`] reports nothing, and calls [`Owner::shutdown`],
/// which releases the driver only for an owner with no blocker and a quiesced volume. The polls end early in
/// three cases, each of which leaves the decision to that same check: the close, a clock read or a poll unwound,
/// or a clock read passed the close by more than `patience_us`, the caller's drain bound on the timeline of
/// [`serve`]. Each clock read gates only the poll that follows it, so the bound ends a drain only while `now()`
/// advances and each close and poll returns; `u64::MAX` drains without a bound. Elapsed time releases nothing:
/// an owner with a blocker left comes back with it in [`Teardown`]. A drain that an unwind ends inside the
/// volume's wait for its terminals (STOP-TAKES-TERMINALS) leaves the controller enabled, with no stop asked of
/// its driver and every buffer held. [`Owner::shutdown`] makes the one driver
/// call this function leaves unguarded, the volume's release, and an unwind there propagates.
pub fn teardown<'s, 'a, 'm, P, D, T>(
    _gate: &HostGate,
    mut owner: Owner<'s, 'a, 'm, P, D, T>,
    mut now: impl FnMut() -> u64,
    patience_us: u64,
) -> Teardown<'s, 'a, 'm, P, D, T>
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    let (mut closed_at, mut left_us) = (0, patience_us);
    let mut drains = contain(|| {
        let from = now();
        closed_at = seal(&mut owner, from, &mut now, patience_us);
        left_us = patience_us.saturating_sub(closed_at.saturating_sub(from));
        owner.close(closed_at);
    })
    .is_ok();
    while drains && owner.blockers().is_some() {
        drains = contain(|| {
            let at = now();
            let waits = at.saturating_sub(closed_at) <= left_us;
            if waits {
                owner.poll(at);
            }
            waits
        })
        .unwrap_or(false);
    }
    let mut tail = Tail::Unread;
    while drains && tail == Tail::Unread && owner.blockers().is_none() {
        drains = contain(|| {
            let pending = |log: &mut SuffixLog| log.pending_records();
            match owner.storage().with_suffix_counted(pending) {
                Ok(records) => tail = Tail::Records(records + owner.unrecorded_fills()),
                Err(CaptureError::Unavailable) => {
                    return now().saturating_sub(closed_at) <= left_us;
                }
                Err(_) => return false,
            }
            true
        })
        .unwrap_or(false);
    }
    owner
        .shutdown()
        .map(|shutdown| Shutdown { tail, ..shutdown })
}

fn seal<'s, 'a, 'm, P, D, T>(
    owner: &mut Owner<'s, 'a, 'm, P, D, T>,
    from: u64,
    now: &mut impl FnMut() -> u64,
    patience_us: u64,
) -> u64
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    let (mut at, mut most) = (from, patience_us / 2);
    while writes(owner, at) {
        let owed = owner.storage().with_suffix_counted(|log| {
            log.seal();
            let blocks = log.backlog(|| None).map_or(0, |backlog| backlog.blocks);
            (blocks > 0).then(|| !log.pending())
        });
        match owed {
            Ok(Some(true)) => most = patience_us / 4 * 3,
            Ok(Some(false)) | Err(CaptureError::Unavailable) => {}
            Ok(None) if owner.fills_unrecorded() => {}
            Ok(None) | Err(_) => break,
        }
        if at.saturating_sub(from) > most {
            break;
        }
        owner.drain(DrainStage::Mutations, at);
        owner.poll(at);
        at = now();
    }
    at
}

fn writes<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    at: u64,
) -> bool {
    !owner.poisoned()
        && !owner.lost()
        && !owner.closing()
        && matches!(owner.authority_state(), State::Serving)
        && (owner.window_basis() != Some(Basis::Record) || owner.record_window_open(at))
        && matches!(owner.volume_metadata_outcome(), MetadataOutcome::Open)
}

/// The names of the recovery phases in a [`recovery_line`], in phase order.
const PHASES: [(&str, RecoveryPhase); RECOVERY_PHASES] = [
    ("initialization", RecoveryPhase::Initialization),
    ("adoption", RecoveryPhase::Adoption),
    ("replay", RecoveryPhase::Replay),
    ("first-safe-hit", RecoveryPhase::FirstSafeHit),
    ("retained-readiness", RecoveryPhase::RetainedReadiness),
    ("fill-readiness", RecoveryPhase::FillReadiness),
];

/// `recovery_line` inlines into its caller as the read of the span's end; the line is formatted out of line.
#[inline(always)]
pub fn recovery_line<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
) -> Option<String> {
    // Nothing else uses this report value, which lets the compiler reduce the read to the one field's load, so
    // a call before the first safe hit copies no report.
    owner
        .recovery_report()
        .phase(RecoveryPhase::FirstSafeHit)
        .end?;
    Some(line_of(owner))
}

/// The line [`recovery_line`] returns for a tenure whose first-safe-hit span has closed, from the report as it
/// stands at this call.
#[cold]
fn line_of<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
) -> String {
    let report = owner.recovery_report();
    let (generation, epoch) = owner.authority_report().tenure;
    let mut line = String::with_capacity(1024);
    let _ = write!(line, "recovery g {} a {}", generation.get(), epoch.get());
    let at = |tick: Option<u64>| tick.map_or_else(|| "-".to_owned(), |tick| tick.to_string());
    for (name, phase) in PHASES {
        let span = report.phase(phase);
        let _ = write!(
            line,
            " {name} {}..{} operations {} rows {}",
            at(span.start),
            at(span.end),
            span.operations,
            span.rows
        );
    }
    let warm = report.warm;
    let _ = write!(
        line,
        " installed {} omitted {} expired {} failed-units {} unread-units {} suffix-damage {} suffix-tails {} \
         suffix-ends {} suffix-dropped {} suffix-unread {} slot-superseded {} slot-withheld {} omitted-places {} \
         failed-reads {} failed-read-units {}",
        warm.installed,
        warm.omitted,
        warm.expired,
        warm.failed_units,
        warm.unread_units,
        warm.suffix_damage,
        warm.suffix_tails,
        warm.suffix_ends,
        warm.suffix_dropped,
        warm.suffix_unread,
        warm.slot_superseded,
        warm.slot_withheld,
        warm.omitted_places,
        warm.failed_reads.count(),
        warm.failed_reads
    );
    let held = owner.fills_held();
    let (units, cause) = held.map_or((0, "none"), |held| (held.units, cause_token(held.cause)));
    let waiting = owner.fills_waiting().map_or(0, |(waiting, _)| waiting);
    let _ = write!(line, " fills-held {units} {cause} fills-waiting {waiting}");
    let count =
        |count: Option<u64>| count.map_or_else(|| "-".to_owned(), |count| count.to_string());
    let (silent, calls) = owner.store_calls().unzip();
    let calls = calls.flatten();
    let _ = write!(
        line,
        " silent-asks {} slow-store-calls {} longest-store-call-us {} volume {}",
        count(silent),
        count(calls.map(|calls| calls.slow)),
        count(calls.map(|calls| calls.longest_us)),
        owner.tenure().active().as_str()
    );
    line
}

fn cause_token(cause: HeldCause) -> &'static str {
    match cause {
        HeldCause::Tail => "until-log-opens",
        HeldCause::Unit => "until-first-publish-failed-unit",
        HeldCause::LeftOut => "until-first-publish-left-out",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FillsWait {
    pub held: Option<FillHold>,
    pub held_since: Option<u64>,
    pub waiting: Option<(u32, u64)>,
    pub awaits_certified: bool,
}

impl std::fmt::Display for FillsWait {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("fills:")?;
        if let Some(held) = self.held {
            let until = match held.cause {
                HeldCause::Tail => "the log opens",
                HeldCause::Unit => {
                    "the first Publish, behind a checkpoint unit that failed its check"
                }
                HeldCause::LeftOut => "the first Publish, as units the load left out",
            };
            write!(f, " {} units held until {until}", held.units)?;
            match self.held_since {
                Some(tick) => write!(f, ", since the load ended at tick {tick}")?,
                None => f.write_str(", since the load")?,
            }
        }
        if let Some((waiting, began_us)) = self.waiting {
            let separator = if self.held.is_some() { ";" } else { "" };
            let behind = match self.awaits_certified {
                true => " behind a removal that waits for the certified end",
                false => "",
            };
            write!(
                f,
                "{separator} {waiting} uploads wait for room{behind}, the first since {began_us} us"
            )?;
        }
        Ok(())
    }
}

pub fn fills_wait<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
) -> Option<FillsWait> {
    let (held, waiting) = (owner.fills_held(), owner.fills_waiting());
    if held.is_none() && waiting.is_none() {
        return None;
    }
    let ended = || {
        owner
            .recovery_report()
            .phase(RecoveryPhase::Initialization)
            .end
    };
    Some(FillsWait {
        held,
        held_since: held.and_then(|_| ended()),
        waiting,
        awaits_certified: owner.storage().awaits_certified(),
    })
}

/// `refusal_line` formats the tenure's GET refusal counts by cause, or returns `None` while every count is
/// zero:
///
/// ```text
/// get-refusals g <g> a <a> busy <n> peer <n> table <n> reads <n> deadline <n> followers <n> volume <volume>
/// ```
///
/// `g` and `a` identify the tenure's generation and epoch. `busy`, `peer`, `table` and `reads` are the fields
/// of [`PressureRefusals`], `deadline` is [`ServeReport::refused_deadline`](crate::net::ServeReport), and
/// `followers` is [`ParkedReport::refused`](crate::net::ParkedReport::refused).
pub fn refusal_line<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
) -> Option<String> {
    let report = owner.serve_report();
    let PressureRefusals {
        busy,
        peer,
        table,
        reads,
    } = report.refused_pressure;
    let deadline = report.refused_deadline;
    let followers = owner.report().parked.refused();
    if [busy, peer, table, reads, deadline, followers] == [0; 6] {
        return None;
    }
    let (generation, epoch) = owner.authority_report().tenure;
    let (generation, epoch) = (generation.get(), epoch.get());
    let volume = owner.tenure().active();
    Some(format!(
        "get-refusals g {generation} a {epoch} busy {busy} peer {peer} table {table} reads {reads} deadline \
         {deadline} followers {followers} volume {}",
        volume.as_str()
    ))
}

#[cold]
fn refusals<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
    record: &mut dyn std::io::Write,
) {
    if let Some(mut line) = refusal_line(owner) {
        line.push('\n');
        let _ = record.write(line.as_bytes());
    }
}

/// `clock_line` formats a held bring-up's clock refusal according to the [`Handover::sink`] record format.
#[cold]
fn clock_line(
    held: &Handover<'_>,
    tenure: Target,
    refusal: LoadRefusal,
    reason: ClockReason,
) -> String {
    let (pid, incarnation) = (held.run.0, held.run.1.get());
    let (shard, volume) = (held.shard.get(), held.holder.volume.as_str());
    let (generation, owner, attempts) =
        (tenure.generation.get(), tenure.owner.get(), tenure.attempts);
    let cause = LoadCause::Clock;
    format!(
        "line=held-load shard={shard} volume={volume} generation={generation} owner={owner} attempts={attempts} \
         pid={pid} incarnation={incarnation} refusal={refusal:?} cause={cause:?} {reason}\n"
    )
}

/// Holds a process with no tenure while it parks in `waiting`: the role its caller expects the records to name
/// for this host behind the attempt that ended, which is `Restart` after a tenure or an acknowledged bump or
/// takeover of this host, `Fresh` after a fresh refusal before its bump or with a bump of unknown reply, and
/// `Retired` for a retired volume. Once per view period it calls `period`, which
/// returns once the period passed, reads `stop`, and rereads its role with [`role`](super::recover::role). A read
/// of `waiting` or of a retired role keeps the park. A restart or fresh role other than `waiting` ends it with
/// [`Rerun::RoleChanged`], and so does every standby or unnamed role: the next incarnation's role read names
/// that role. A set `stop` ends the park
/// with [`Exit::Stopped`], and a role read that unwinds ends it with [`Rerun::Unwound`] ([`wait_with`]).
///
/// If a role read fails and the client remains usable, the park waits until the next period to retry. A failed
/// role read on a withdrawn client ends the park with [`Rerun::Records`], so the next incarnation reads the role
/// through a client opened from the durable watermark. The park issues only role reads.
pub fn wait<S: Store, L: WatermarkLog>(
    gate: &HostGate,
    waiting: Role,
    (shard, holder): (Shard, &Holder),
    client: &mut Client<S, L>,
    stop: &AtomicBool,
    period: impl FnMut(),
) -> Exit {
    wait_seen(gate, waiting, (shard, holder), client, stop, period, |_| {
        false
    })
}

/// [`wait`], with each role read shown to `seen` ahead of the park's judgment of it: every read that returned, and
/// every read that failed on a usable client. A role read that unwinds, and one that fails on a withdrawn client,
/// ends the park and reaches no `seen`. `seen` sees the reads [`wait`] makes and no other. Each of them, the first
/// among them, follows a call of `period` and the stop check, so a `stop` that is set by then ends the park with
/// no read and no call of `seen`. `seen` runs outside the read's unwind boundary, as `period` does.
/// A `true` from `seen` ends the park with [`Rerun::RoleChanged`] ahead of [`wait`]'s role judgment.
pub(super) fn wait_seen<S: Store, L: WatermarkLog>(
    gate: &HostGate,
    waiting: Role,
    (shard, holder): (Shard, &Holder),
    client: &mut Client<S, L>,
    stop: &AtomicBool,
    period: impl FnMut(),
    mut seen: impl FnMut(&Surveyed) -> bool,
) -> Exit {
    let parked = |read: Surveyed, _: &mut Client<S, L>| {
        if seen(&read) {
            return Some(Err(Exit::Rerun(Rerun::RoleChanged)));
        }
        match read {
            Ok((Role::Standby { .. } | Role::Unnamed, ..)) => {
                Some(Err(Exit::Rerun(Rerun::RoleChanged)))
            }
            Ok((read @ (Role::Restart | Role::Fresh), ..)) if read != waiting => {
                Some(Err(Exit::Rerun(Rerun::RoleChanged)))
            }
            _ => None::<Result<std::convert::Infallible, Exit>>,
        }
    };
    match wait_with(gate, (shard, holder), client, stop, period, parked) {
        Err(exit) => exit,
        Ok(never) => match never {},
    }
}

/// What one view period's role read returned: the role, and the volume record and the shard record of that read.
pub type Surveyed = Result<(Role, VolumeRecord, ShardRecord), StoreError>;

/// [`wait`] and [`stand_by`](super::recover::stand_by) share this loop. If `stop` is set, the loop returns
/// [`Exit::Stopped`] before reading the role. The loop returns the first value `act` produces. If the role read
/// fails and `client.withdrawn()` is true, `wait_with` returns `Err(Exit::Rerun(Rerun::Records))` before calling
/// `act`. A role read that unwinds, in the store or in its watermark log, ends the wait
/// `Err(Exit::Rerun(Rerun::Unwound))`: the read runs inside an unwind boundary, and `period` and `act` run
/// outside it. For all other role reads, `act` decides whether to end the wait and handles enrollment for the
/// unnamed host or takeover for the standby.
pub fn wait_with<S: Store, L: WatermarkLog, X>(
    _gate: &HostGate,
    (shard, holder): (Shard, &Holder),
    client: &mut Client<S, L>,
    stop: &AtomicBool,
    mut period: impl FnMut(),
    mut act: impl FnMut(Surveyed, &mut Client<S, L>) -> Option<Result<X, Exit>>,
) -> Result<X, Exit> {
    loop {
        period();
        if stop.load(Ordering::Acquire) {
            return Err(Exit::Stopped);
        }
        let Ok(read) = contain(|| survey(client, shard, holder)) else {
            return Err(Exit::Rerun(Rerun::Unwound));
        };
        if read.is_err() && client.withdrawn() {
            return Err(Exit::Rerun(Rerun::Records));
        }
        if let Some(acted) = act(read, client) {
            return acted;
        }
    }
}

#[cfg(test)]
#[path = "serve_clock_line_tests.rs"]
pub(super) mod clock_line_tests;
#[cfg(test)]
#[path = "serve_deadline_tests.rs"]
mod deadline_tests;
#[cfg(test)]
#[path = "serve_loop_tests.rs"]
pub(super) mod loop_tests;
#[cfg(test)]
#[path = "serve_progress_tests.rs"]
mod progress_tests;
#[cfg(test)]
#[path = "serve_record_tests.rs"]
pub(crate) mod record_tests;
#[cfg(test)]
#[path = "serve_suspend_tests.rs"]
mod suspend_tests;
#[cfg(test)]
#[path = "serve_tests.rs"]
pub(crate) mod tests;
