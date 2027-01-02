//! One incarnation of an owner process, from its `Starting` status to its one exit, as non-test code that takes its
//! gates, clocks, disk, transport and store from its caller. [`begin`], [`standby`], [`settle`] and [`turn`] are
//! the phases a caller that steps its owners on one thread calls, with [`unwound`] behind a turn that unwound;
//! [`incarnate`] is the blocking driver over them, with [`bring_up`] and [`serve`] as its two loops.
//!
//! Invariants:
//!
//! - HOST-GATE: every function here takes its gates as parameters and constructs none.
//! - STARTING-ORDER: [`begin`] publishes a `Starting` status that carries the caller's run before its first store
//!   read and before its sequence can reach a device, and runs no sequence where the cell refused that status.
//! - STANDBY-UNCONNECTED: [`standby`], which [`begin`] reaches for a role read of `Role::Standby` or `Role::Unnamed`,
//!   ahead of every fencer, builds that role's fencer, its signals and its call of [`stand_by`]. It builds the
//!   fencer over a connect that has not run and hands it straight to the arm, which calls it only inside a
//!   takeover, behind that takeover's acknowledged write: a standby's wait holds no disk. The incarnation keeps
//!   its caller's transport, unstopped, through the wait.
//! - ONE-EXIT: [`incarnate`] returns one [`Exit`]. An exit that parks holds the process in the loop of
//!   [`wait`](super::serve::wait), in the role
//!   its outcome implies ([`Parking`]), and runs no second recovery; the way the park ended comes back beside the
//!   exit. What a park publishes follows where it
//!   comes from. Behind a served tenure, one that reached `Live`, it publishes the tenure's ending status as its
//!   parked status; duties that hold no status link have no ending status, and a park behind them publishes the
//!   `Starting` status as parked, with the exit's label and no entry. With no served tenure it publishes
//!   nothing behind its `Starting` status, so the agent's
//!   silence rule reads the host as it reads a process that holds no tenure; the exceptions publish a parked
//!   status with the exit's label. Behind an end of [`begin`] the park chooses what it begins on in one order
//!   and takes the first that stands. First, the status of a restart refused `restart::Check::Named` or the
//!   `PageCap` of `restart::Check::Coverage` ([`Unbegun::unrepaired`], which `recover::uncompletable_status`
//!   fills by the exit, for those two refusals alone): the park begins on it and judges no role read for
//!   a name, as the further exception below states. Second, another refusal's status ([`Unbegun::unheld`]):
//!   [`incarnate`] parks a restart refused `Unheld` on the status
//!   of `recover::unheld_status`, and a restart or a fresh role refused [`Refusal::SingleReach`] over a record of
//!   `Instance` or `Attached` reach on the status [`begin`] builds for that refusal; the entry of each carries
//!   the refusal. That status determines what the park publishes regardless of the shard named by a role read:
//!   the park publishes it from its start and keeps it while another shard's name comes and goes on the volume's
//!   record, since it judges no role read for the name. Third, a fresh acquisition's request to retire
//!   ([`Unbegun::requested`]): its park publishes the status that carries the entry of that request (REQUEST-PARK
//!   in [`recover`](mod@super::recover)), which [`begin`] builds for a fresh acquisition alone: a role read of
//!   `Role::Fresh`, or a restart role's resumed first acquisition, whose end holds a fresh sequence's cause. With none
//!   of the three, the rule of another shard's name decides: a
//!   volume record that names
//!   another shard while the shard record still names this
//!   host owner and that volume active: its park publishes a parked status with no entry, since a known local
//!   refusal is no silence on the host's detector. Where
//!   the role read returned such a pair, and a retired role behind it ([`Unbegun::foreign`]), the park
//!   publishes from its start. Behind every other end ahead of a tenure that parks with no status, which can meet a name that
//!   landed behind its role read, the park judges one of its own role reads, which stand behind the caller's
//!   stop (STOP-BEFORE-WAIT): its first, whether that read returns the two records or fails on a usable client.
//!   Once a park publishes for such a pair, its first successful role read whose volume record names its own shard or none clears the parked status and ends the park with [`Rerun::RoleChanged`].
//!   Where the judged read returns any other pair, or fails, the park publishes
//!   nothing for its life: a name that lands behind the judged read leaves the host silent to the agent past the
//!   restart grace, so its standby can be declared. A first read that fails on a usable client closes the
//!   judgment as one that returns does: the park reads its role again a period later, and no later read is
//!   judged. A further exception publishes a parked status with the exit's label and one entry: a shared-reach
//!   restart's refusal of a shard record that no host can complete on, whose named checkpoint the volume's layout
//!   cannot hold or whose page cap lies below the encoded empty coverage page (`recover::uncompletable`), which is
//!   a known local
//!   refusal of the same kind. Its entry holds the role `Owner`, the park's phase and the refusal's recovery
//!   part, with no tenure and no target, so a report states which check the restart refused
//!   (`recover::uncompletable_status`). That park publishes from its start, under another shard's name too, and
//!   judges no role read for such a name: it keeps the status of its refusal where the name comes and goes. It
//!   ends [`Rerun::RoleChanged`] at its first role read, the park's first among them, that returns the restart
//!   role over a shard record that passes the checks of `restart::completable`: it clears its parked status at
//!   that end, and the next incarnation runs the restart. A pair that carries another shard's name reads as a
//!   retired role, which keeps the park, so the park ends on no read of such a pair. A restart refused for want
//!   of a holder parks on the status of its refusal as well (`recover::unheld_status`). Every other park that a
//!   shared-reach restart's refusal leaves with no served tenure keeps the rules above and publishes nothing as
//!   it begins, the park on a record that names suffixes alone and the park behind a host-local refusal among
//!   them. A bring-up short of `Live` has two exceptions of its own, one for each of two exits. A refused
//!   device parks on the status of that refusal (`recover::device_status`). Apart from it, a request to retire
//!   parks on the status that carries the entry of that request (REQUEST-PARK), which is built from the owner in
//!   the bring-up's custody and kept only where [`settle`] leaves the exit the request. The park
//!   offers a request's status to the cell as it begins and ahead of each call of `park`, as every parked status;
//!   an offer is no receipt, and a cell that the link side holds takes none. A report can carry
//!   the entry only while the agent's last receipt of that status is within its staleness bound
//!   ([`STALE_US`](super::agent::STALE_US)), no later status of the volume has replaced it in the agent's table and
//!   the entry fits under the report's cap of 128 entries. Each of the three is needed and none promises a
//!   report that carries the entry, so a report without the entry does not show that the
//!   park ended. A status the agent received is not taken back where the park ends or clears its own: with no
//!   later status of the volume and room under the cap, the entry leaves the reports once that receipt is older
//!   than the bound, three status periods, and a receipt of exactly that age is still fresh. A standby's wait that
//!   ends ahead
//!   of a tenure ends
//!   through an exit that does not park. A park reads the role through the store client: an exit that parks
//!   behind a lane whose end unwound has no client left and runs no park, which the result shows as an exit
//!   that parks beside no park's end and no client. An unwind of the caller's `stop` or `park`, or of
//!   [`bring_up`]'s setup ahead of its first turn, is no exit: it leaves through [`incarnate`]. So does an
//!   unwind of the caller's code inside a standby's wait, which [`stand_by`] calls outside its unwind boundary
//!   and only while its fencer holds no disk: the view period, which is the driver's `park`, the witness
//!   clock, the step that persists the local record, a store request of the wait's enrollment, and the lookup
//!   of a peer's instance that a takeover asks. A standby retains the vetting step until the driver drops it.
//!   A vetting step
//!   that [`begin`] did not call is dropped inside an unwind boundary of [`incarnate`]: a drop that unwinds
//!   does not leave, and the incarnation ends [`Rerun::Unwound`] with its open reported. Behind an unwind
//!   that leaves through [`begin`] the driver drops the uncalled step inside that boundary too and resumes
//!   the unwind with its own payload. At its end each phase drops what it still holds of the serving clock, the
//!   connect and the [`Single`] admission, each in a separate unwind boundary. LENT-DROPS
//!   in [`super`] lists the lent values whose drop the incarnation contains, with the paths, and holds every
//!   other value its caller lends to a drop that does not unwind.
//!   When `begin` fills [`Unbegun::unheld`], `parked` publishes that status at park entry and before each call of
//!   `park`.
//! - FALLBACK-PAIRED: a bring-up that ends short of `Live` reaches [`settle`], which calls [`fall_back`] exactly
//!   once, inside an unwind boundary, ahead of its own hand-over of a final status the bring-up left
//!   unpublished and of the custody's release. [`incarnate`] hands [`settle`] the checkpoint the tenure's warm
//!   source names, read ahead of the bring-up, and the fallback clears that checkpoint alone. A bring-up hands
//!   a final status over itself, ahead of [`settle`] and its fallback, for a held load whose checkpoint the
//!   fallback's verdict does not drop, for a setup fault and for a hold over a root of an unsupported version
//!   (HELD-LOAD and EARLY-END in `serve`), so a status in the cell does not show that the fallback ran. A
//!   bring-up whose setup unwinds ahead of its first turn ends with nothing returned and reaches no fallback
//!   (ONE-EXIT). The fallback also decides the park of a warm bring-up at the bound of held warm ends
//!   (HELD-WARM-PARK in [`fallback`](super::fallback)): the exit [`settle`] returns then parks in the restart
//!   role, behind the caller's stop, and that park publishes nothing, so the agent keeps the last status the
//!   cell took of the incarnation. That is the held final status where the bring-up or [`settle`] handed one over,
//!   which an agent that runs on keeps by HELD-RESTART-LATCH in [`agent`](super::agent), and an agent that starts
//!   inside the park never reads; the EARLY-END status of an unsupported root or of a hold whose authority
//!   withdrew for a detected suspend, neither of which takes a latch; and
//!   the incarnation's last status, `Starting`, a `Recovering` status of the load's progress or the `Standby`
//!   status of a wait whose takeover acquired the tenure, for every end that handed none over: a load that ended
//!   with no refusal ahead of its stage's account, a turn that unwound, a hold that is no refusal of the load
//!   and hands over no EARLY-END status,
//!   and a hand-over the cell refused on every try, whose status waits unpublished for the park's end.
//! - UNPROVEN-PARK-READS-NOTHING: the park of HELD-WARM-PARK behind a bring-up whose turn unwound issues no
//!   request on the store client, a role read among them, and no device command: a store call can stand behind
//!   that unwinding that no tally counted (CYCLE-NEEDS-PROOF in [`turns`](super::turns)). The custody's release
//!   and the caller's stop stand ahead of it as ahead of every park, and the refused open the caller is told
//!   ahead of that stop names the unwinding as its cause, as does the park's line on the sink, which ends
//!   ` cycle=unproven` ([`Composition::sink`]). That park waits for the stop request alone and ends
//!   [`Exit::Stopped`]: no changed role, and no takeover of its shard, ends it, and it ends with its process.
//! - FOUR-BUILDERS: serving duties come from [`Duties::over`], which [`Duties::new`] wraps, and from the in-place
//!   form of each of the builders `capturing`, `rolling`, `requesting` and `linked` whose inputs the caller gave
//!   (`set_capturing`, `set_rolling`, `set_requesting` and `set_linked`, which the by-value builders wrap). A
//!   refused capture policy ends the tenure before it serves.
//! - STOP-BEFORE-WAIT: the caller's stop takes the custody an incarnation leaves, the transport beside the disk
//!   side, before the store lane ends and before a park begins, so a stalled store job holds no driver back. An
//!   incarnation whose connect never ran took no custody of a disk, and where it parks it hands its transport
//!   alone to the stop ahead of its park ([`Held::Transport`]), since a parked process holds no device. Where
//!   the caller's stage attached its controller ahead of the
//!   records and no connect took it, the caller's stop quiesces that controller to its proven stop as well: that
//!   withheld attach is the one device work ahead of the records (the WITHHELD invariant of
//!   `storage::device::spdk::withheld`), which resets and connects this host's own
//!   controller, with no host identifier, no reservation command and no read or write. An incarnation whose
//!   connect ran and returned an attach error took no disk either, and its connect closure retains any
//!   controller that its partial attach left attached ([`Connected`](super::fencer::Connected)): it hands the
//!   stop its transport in the custody that says so ([`Held::Refused`]), once, on an exit that parks and on one
//!   that does not, and the stop settles or proves that controller. A park follows only a
//!   stop that returned `Ok`, and that `Ok` covers every device of the custody the stop was handed: the
//!   transport's, the disk side's, the controller of the caller's stage that no connect took, and behind a
//!   refused connect any controller the connect closure retained. An
//!   incarnation whose connect never ran, or unwound and returned nothing, and that does not park returns the
//!   transport
//!   in the
//!   result with no stop. The last driver call of a custody's release, the one that consumes a quiesced volume
//!   or shuts an owner down, runs inside an unwind boundary: where it unwinds, the stop takes what the unwind
//!   left ([`Held::Unwound`]) and the incarnation ends [`Rerun::Unwound`]. The order holds for the lane the
//!   caller's `lane` closure hands back: a lane that the closure started and then lost ends inside the closure.
//! - CAUSE-KEPT: a refused open's [`Cause`] is the value the refusing step returned, where the step returns a
//!   typed value ([`cause`](super::cause) lists them); a record of another reach is refused with the check
//!   [`begin`] builds for it. A standby's wait that ends ahead of a tenure is a refused open too: its cause is
//!   the one [`stand_by`] returned, for a takeover whose refusal ends the incarnation, and its exit otherwise.
//!   The other ends ahead of a tenure and of serving carry no value of their own, and
//!   their cause is the exit: a fault that holds the refusal's text for a `Starting` status the cell refused, a
//!   volume read that returned another volume's record, records the caller's vetting step refused, serving
//!   periods that pass their window, a lane that started with a job outstanding and a capture policy that was
//!   refused; a fault that holds the kind of the start's error alone, and none of its text, for a lane that
//!   failed to start; and a rerun, which holds no text, for a role read that failed and for an unwind of the
//!   role read, of the caller's code ahead of the sequence, of a bring-up's own turn, of the lane's start or
//!   of its error's drop, of the reading behind it or of the duties' build.
//!   For a single-reach device, a standby role returns `Exit::Fault` with message [`UNSERVED`].
//! - ONE-LINE: [`incarnate`] offers one open line for each open to the writer its caller gave
//!   ([`Composition::opens`], which states the line's form), directly ahead of the call that tells the caller's
//!   `opened`, and no other code of the crate writes one. The wait of a standby or unnamed role that ends ahead
//!   of a tenure, at a stop request with no takeover begun among its ends, is a refused open, and the
//!   incarnation offers that open's line.
//! - RETIRE-HANDED: a restart whose own sequence refused with a request to retire publishes nothing behind its
//!   `Starting` status, but for the park under another shard's name (ONE-EXIT), and [`incarnate`] hands the
//!   request to its caller instead: a [`Retiring`], built from the exit, the volume's recovery status and the
//!   shard record the role read returned, given once to the caller's intake inside an unwind boundary, behind
//!   the caller's stop and ahead of the park. The handover is no status: it passes no status cell and has no
//!   effect on the host's health. The park behind it is read as ONE-EXIT states for a park with no handover:
//!   with no parked status its `Starting` status stays under the agent's silence clock, and under another
//!   shard's name its entryless parked status stands aside from that clock while the agent's receipt of it is
//!   fresh. The intake's answer is
//!   the receipt. A request the intake refuses, or whose intake unwinds, comes back in [`Ending::unreceived`],
//!   becomes no status, and no answer starts or bars the park. A fresh acquisition's request and a bring-up's
//!   are handed to no intake: each has a parked status built for it (REQUEST-PARK), and so has the request of
//!   a restart role's resumed first acquisition, which is a fresh acquisition's. So an incarnation that ends
//!   ahead of serving on a request to retire either has a parked status built for that request, which its
//!   park alone offers, or hands the request to the intake, and never both. A park follows only a proven stop
//!   (STOP-BEFORE-WAIT): behind a stop that is not proven a request of the first kind is published by nobody
//!   and handed to no intake, and the incarnation's exit alone names its target, while a request of the
//!   second kind is handed to the intake all the same, with no park behind it.
//!
//! What ends each wait of an incarnation: [`begin`]'s wait for the agent's take polls `now_us` and yields the
//! thread between readings; a sequence's device steps are timed on [`Device::clock`]; a standby's wait is
//! [`stand_by`]'s, which waits in the caller's view period, a status period or half a detector window a call at
//! most and one microsecond at the least, and reads the stop flag between the calls; the bring-up and the drains
//! of [`settle`] and of a teardown poll `now_us` with no yield; a park waits in the caller's `park`, a status
//! period a call at most, and reads the stop flag; and the lane's end is the lane's own. Each wait that is
//! bounded on `now_us` (the take's, bounded by [`Announce::taken_us`], and the drains', bounded by the patience)
//! ends on its bound only as the readings of `now_us` advance inside the call: a clock that stands still never
//! ends one, and never ends a drain at a patience of zero either; a take's bound of zero waits for no take. So a
//! caller on one thread passes a clock that advances with its readings, whatever else that clock drives.
//!
//! A single-reach bring-up runs its renewal reads and label writes on the owner's thread, between two readings of
//! `now_us`: a slow store call delays the stop-flag check and [`Owner::poll`] until the call returns.

use std::cell::Cell;
use std::fmt;
use std::num::NonZeroU32;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::cause::Cause;
use super::duties::{CaptureRefusal, Duties, Linked, PassEnd, Periods, Records, STATUS_US};
use super::exit::{Exit, Refusal, Rerun};
use super::fallback::{Fallback, fall_back};
use super::fencer::{Admit, Connect, Fencer, Release};
use super::gate::HostGate;
use super::inputs::{self, Inputs};
use super::lane::{Lane, Plane};
use super::link::{Incarnation, Link, Run, Status, StatusCell};
use super::recover::{
    Ended, Reached, Recovery, Role, Selected, Settling, Signals, Sources, Tenure, Vet,
    device_status, discarded, fresh_request, fresh_request_status, fresh_rerun_status, gaining,
    hand_over, held_status, recover, retried, stand_by, survey, uncompletable_status,
    unheld_status,
};
use super::renewal::Renewal;
use super::serve::{
    Attachment, Custody, Endpoint, Handover, Served, Surveyed, Teardown, Unbrought, bring_up,
    ended, progress_until, serve, teardown, wait_seen,
};
use super::time_namespace;
use crate::bind::{NvmeBinding, identity_reach};
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::{ControlPlane, InstanceId};
use crate::failover::bounds::Bounds;
use crate::failover::flip::{VolumeMismatch, volume_state};
use crate::failover::fresh::Refusals;
use crate::failover::identity::Key as ReservationKey;
use crate::failover::planned::{Deadline, RequestKey};
use crate::failover::poll::Holder;
use crate::failover::reconcile::StandbyGate;
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    Execution, Host, NamedCheckpoint, Reach, ShardRecord, VolumeId, VolumeRecord,
};
use crate::failover::report::{
    Ended as Label, Phase, RecordedRole, Recovery as RecoveryPart, RecoveryCheck, RecoveryKind,
    RecoveryNext, RecoveryRefusal, RecoveryStatus, StoreClass, VolumeEntry,
};
use crate::failover::restart::{self, LocalSource};
use crate::failover::retire::Target;
use crate::failover::single_reach::{self, HoldRecords, HoldSource, SingleReachCheck};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};
use crate::net::{Blockers, Datagrams, Owner, Shutdown};
use crate::storage::checkpoint::{Cut, SuffixBounds};
use crate::storage::store::{Client, Store, WatermarkLog};
use crate::storage::{
    BufferArena, CaptureConfig, CaptureError, CapturePolicy, CommandTable, Disk, EngineBudget,
    OpenReason, Platform, QuiesceProgress, ServingClock, SpdkAttachError, Volume, VolumeReport,
    WarmSource, contain,
};

pub use super::serve::{turn, unwound};

/// The fault of an incarnation whose `Starting` status the cell refused on every try.
pub const UNANNOUNCED: &str = "incarnation: the status cell refused the Starting status";
/// The fault of an incarnation whose volume read returned another volume's record. The store client refuses a
/// record that names another key than the one read, so this is [`begin`]'s own check behind the client's: no
/// store reply is known to reach it.
pub const MISREAD: &str = "incarnation: the volume read returned another volume's record";
/// The fault of an incarnation whose caller's vetting step refused the records of its role read; the step's
/// reason follows it.
pub const UNVETTED: &str =
    "incarnation: the caller's vetting step refused the records of the role read";
/// For `Role::Standby`, [`begin`] appends `: {check:?}` to `UNSERVED`. [`standby`] faults with `UNSERVED` itself.
pub const UNSERVED: &str = "incarnation: the device serves no standby over the shard record";
/// The fault of an incarnation whose serving periods do not keep their window under the bounds of its inputs.
pub const UNWINDOWED: &str =
    "incarnation: the serving periods pass the window of the inputs' bounds";
/// When the store's `request_us` exceeds the serving periods' `store_deadline_us`, `incarnate` returns an
/// `Exit::Fault` whose message starts with [`UNBOUNDED`] and reports `request_us` followed by `store_deadline_us`.
pub const UNBOUNDED: &str = "incarnation: a store request can outlast the periods' store deadline";
/// The fault of an incarnation whose store lane came from its start with a job outstanding: the duties are
/// built over an idle lane alone.
pub const OUTSTANDING: &str = "incarnation: the store lane started with a job outstanding";
pub const UNCOMPOSED: &str = "next start: a request intake with no composition";

/// The run an incarnation publishes as, and the link it publishes to.
pub struct Announce<'l> {
    pub link: &'l Link,
    /// The process id and incarnation the supervisor gave this run, which every status of it carries.
    pub run: Run,
    /// The exit label of the volume's last end, as the starter gave it to this run, and `None` for a first
    /// start. The `Starting` status and each ordinary status of the run carry it. The statuses a standby's wait
    /// publishes are [`stand_by`]'s and carry none. A parked status carries the
    /// label of this run's own exit in its place. A final status of an end ahead of serving carries the label of
    /// the exit it was handed over under: `Held` for a held status, and the exit's own for the three ends
    /// of EARLY-END in [`recover`](mod@super::recover). That is the label of this run's exit but in two cases.
    /// Where the custody's
    /// release behind a hand-over of the bring-up unwinds, that release ends the run [`Rerun::Unwound`] behind
    /// the hand-over ([`settle`]). Where the fallback parks a warm bring-up at the bound of held warm ends, the
    /// held status handed over ahead of it carries `Held` and the run's exit is the park's.
    pub ended: Option<Label>,
    pub unsettled: bool,
    /// The tries of the `Starting` publication and of each hand-over of a final status.
    pub tries: NonZeroU32,
    /// How long [`begin`] waits for the agent to take the `Starting` status before its role read, in microseconds
    /// of its clock, capped at [`STATUS_US`]. Zero reads the clock once and waits for no take. The wait ends at
    /// the take or as the clock's readings pass the bound, so the clock must advance with its readings.
    pub taken_us: u64,
}

/// What a fencer is built from: the connect its sequence runs at its first device step, the arena its table is
/// built over and the clock its steps are timed on.
pub struct Device<'a, P: Platform, C> {
    pub connect: C,
    pub arena: &'a BufferArena<P>,
    pub clock: &'a dyn ServingClock,
    /// `Some` supplies the [`Fencer::single_reach`] inputs when one host reaches the device. `None` denotes
    /// shared reach.
    pub single: Option<Single<'a>>,
}

pub struct Single<'a> {
    /// [`begin`] requires `mapped.volume` to match the holder's volume.
    pub mapped: NvmeBinding,
    /// The fresh sequence calls `admit` after its local record, hold and enrollment writes and before its bump.
    /// `Fresh::run` returns `Err(Binding)` if `admit(reach)` differs from `mapped`.
    pub admit: Admit<'a>,
}

type Lent<'a, C> = (Box<dyn ServingClock>, C, Option<Admit<'a>>);

/// [`unsequenced`] ends [`begin`], [`standby`] or [`incarnate`] ahead of fencer creation. It
/// drops `clock`, `connect`, and `admit` in that order, each through a separate call to [`discarded`].
fn unsequenced<'a, D: Disk, C>(
    (clock, connect, admit): Lent<'a, C>,
    exit: Exit,
    cause: Option<Cause>,
) -> Box<Ended<'a, D>> {
    let unclocked = discarded(clock, unconnected(exit, cause));
    discarded(admit, discarded(connect, unclocked))
}

fn unconnected<'a, D: Disk>(exit: Exit, cause: Option<Cause>) -> Box<Ended<'a, D>> {
    Box::new(Ended {
        exit,
        device: Release::Unconnected,
        refusal: None,
        cause,
        bumped: false,
    })
}

/// What a standby's wait is told beside the incarnation's link, its run and the volume's recovery status: the
/// stop flag, the view period, the clock a nomination's expiry is read against, the detector window and the step
/// that makes the host's local record durable. [`Signals`] states the first four as [`stand_by`] takes them, and
/// [`stand_by`] the last. A role that holds a sequence of its own reads none of them. The three closures drop
/// where [`begin`] or [`standby`] returns, outside every unwind boundary and behind a takeover's tenure where
/// one was acquired: a caller passes closures whose drops do not unwind, as the driver's own do not.
pub struct Waiting<'w, W, T, F> {
    /// Ends the wait [`Exit::Stopped`] when set ([`Signals::stop`]).
    pub stop: &'w AtomicBool,
    /// Waits until the view period passed or the bound it is given passed, whichever comes first, and returns
    /// whether the period passed ([`Signals::period`]).
    pub period: W,
    /// The observer's `CLOCK_BOOTTIME` in microseconds ([`Signals::now`]). The arm reads a nomination's expiry
    /// against it, paces the wait's publications on it and dates each takeover's attempt on the volume's
    /// recovery status at its reading, which a status of the takeover's tenure then ages on the turn clock: it
    /// reads the turn clock's timeline, in its epoch and its unit.
    pub now: T,
    /// The detector window in microseconds ([`Signals::window_us`]). The wait bounds each call of the view
    /// period by half of it, by a status period at the most and by one microsecond at the least, so a window
    /// under four microseconds asks a period that honors its bound to return every microsecond.
    pub window_us: u64,
    /// Makes the host's local record durable under the key of its live attach, ahead of the wait's one
    /// enrollment write, as [`stand_by`] states for its `persist`.
    pub persist: F,
    /// [`Composition::attached`].
    pub attached: &'w mut dyn FnMut() -> bool,
}

/// Where [`begin`] left an incarnation.
#[must_use = "an end carries what the fencer released, which the caller stops, and a status left unpublished"]
pub enum Begun<'a, P: Platform, D: Disk> {
    /// The sequence of `role`, a restart or a fresh first acquisition, acquired its tenure, or the takeover of
    /// a standby role did. The role is the one [`begin`]'s role read named: a standby's target there is that
    /// read's. The takeover replaced the `(g, owner, E)` its nomination named, and the tenure states the
    /// successor's, which the takeover's own write made.
    Tenure {
        tenure: Box<Tenure<'a, P, D>>,
        role: Role,
    },
    /// The incarnation ended ahead of a tenure: the `Starting` status went unpublished ([`UNANNOUNCED`]), the
    /// role read failed ([`Rerun::Records`]) or unwound ([`Rerun::Unwound`]), a reading of the turn clock or the
    /// lookup of an instance unwound ahead of the sequence ([`Rerun::Unwound`]), the volume read returned another
    /// volume's record ([`MISREAD`]), the record's reach is none the handed device serves, the caller's
    /// vetting step refused the records ([`UNVETTED`]) or unwound ([`Rerun::Unwound`]), [`recover`] ended, or
    /// [`standby`]'s wait ended.
    /// [`begin`] also refuses a restart or a fresh role for a `mapped.volume` other than the holder's and for an
    /// `Err` of `Fencer::try_single_reach`.
    Ended(Box<Unbegun<'a, D>>),
}

/// The role a park waits in, as the incarnation's outcome implies it: the role the records are expected to name
/// for the host once the incarnation ended. A read of that role or of a retired role keeps the park, and every
/// other role ends it ([`wait`](super::serve::wait)). It holds no standby and no unnamed role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parking {
    /// Behind an acquired tenure, a restart's refusal, and a fresh sequence whose bump is known to have
    /// committed: the record names the host owner at `E > 0`.
    Restart,
    /// Behind a fresh refusal ahead of its bump or with a bump of unknown reply.
    Fresh,
    Retired,
}

impl Parking {
    /// The role a park waits in behind an incarnation that ended in `role` ahead of a tenure, where `bumped` is
    /// [`Ended::bumped`]. `None` for a standby role and for an unnamed one.
    fn behind(role: Role, bumped: bool) -> Option<Self> {
        match role {
            Role::Restart => Some(Self::Restart),
            Role::Fresh if bumped => Some(Self::Restart),
            Role::Fresh => Some(Self::Fresh),
            Role::Retired => Some(Self::Retired),
            Role::Standby { .. } | Role::Unnamed => None,
        }
    }
}

impl From<Parking> for Role {
    fn from(parking: Parking) -> Self {
        match parking {
            Parking::Restart => Self::Restart,
            Parking::Fresh => Self::Fresh,
            Parking::Retired => Self::Retired,
        }
    }
}

/// An incarnation that ended ahead of a tenure.
pub struct Unbegun<'a, D: Disk> {
    pub exit: Exit,
    /// The refused open's cause: the one [`recover`] or [`stand_by`] returned, the reach check [`begin`] built
    /// for a record of another reach, or else the exit.
    /// A refusal by [`begin`] stores `Cause::Open(OpenReason::SingleReach(check))` with its [`SingleReachCheck`].
    pub cause: Cause,
    /// The class of the sequence's own refusal, as the volume's recovery status took it ([`Ended::refusal`]).
    pub refusal: Option<RecoveryRefusal>,
    /// What the sequence's fencer released. A standby's wait that started no takeover, or whose takeover ended
    /// ahead of its connect, released [`Release::Unconnected`]; a sequence or a takeover whose connect returned
    /// an attach error released [`Release::Refused`].
    pub device: Release<'a, D>,
    /// The role the records named for the host, `None` where the incarnation ended ahead of its role read, on an
    /// unwind of the caller's code ahead of the sequence, or on a volume read that returned another volume's
    /// record ([`MISREAD`]).
    pub role: Option<Role>,
    /// The role a park behind this end waits in. `None` where the incarnation ended ahead of its role read, on an
    /// unwind of the caller's code ahead of the sequence, or on a volume read that returned another volume's
    /// record ([`MISREAD`]), each through an exit that does not park, and for a standby or unnamed role, whose wait ends
    /// through no exit that parks.
    pub parking: Option<Parking>,
    /// Whether the role read returned a volume record that names another shard than the shard record's while the
    /// shard record names this host owner and the volume active (HOLD-UNDER-NAMED-SHARD in `failover::flip`).
    /// The retired role of such a read is a refusal this host knows, so the park behind it publishes a parked
    /// status from its start (ONE-EXIT). False for every other end, a retired role of any other cause among them,
    /// and a restart that met such a name at a later read of its own sequence: this phase reads no record behind
    /// its sequence's end, ahead of the caller's stop (STOP-BEFORE-WAIT), and the park behind that end takes its
    /// parked status at the one role read of its own that it judges ([`incarnate`]).
    pub foreign: bool,
    /// The parked status of a shared-reach restart that refused a shard record that no host can complete on
    /// (`recover::uncompletable_status`), which the park behind this end publishes from its start, under another
    /// shard's name too, until a read of the restart role returns a record that passes the checks of
    /// `restart::completable` (ONE-EXIT).
    /// `None` for every other end.
    pub unrepaired: Option<Status>,
    /// The final status of this end where its hand-over failed on every try: the [`held_status`] of a restart
    /// held behind its bump, whether the bump's reply is unknown or the bump was refused as unsent, or the
    /// status of a fresh acquisition's refusal that reruns (`recover::fresh_rerun_status`).
    pub unpublished: Option<Box<Status>>,
    /// Holds the status of `Refusal::Restart(Check::Unheld)`, or of [`Refusal::SingleReach`] over a record whose
    /// reach is `Instance` or `Attached`.
    /// When `unheld` is `Some`, [`incarnate`] parks on that status even if `requested` is `Some` or `foreign` is true.
    /// The park behind this end publishes it from its start and keeps it under another shard's name (ONE-EXIT).
    /// `None` for every other end.
    pub unheld: Option<Status>,
    /// The parked status of a fresh first acquisition that refused with a request to retire (REQUEST-PARK in
    /// [`recover`](mod@super::recover)), which the park behind this end publishes from its start: a role read of
    /// `Role::Fresh`, or a restart role's resumed first acquisition. `None` for every other end.
    pub requested: Option<Status>,
}

/// Publishes the incarnation's `Starting` status, reads its role and runs the sequence of a restart, fresh or
/// retired role through a fencer over `device`, or, for a role read of `Role::Standby` or `Role::Unnamed`, the wait and
/// the takeover of [`standby`]. `now_us` is the owner's turn clock: its first reading dates the
/// incarnation's start in `recovery`, and with [`Announce::taken_us`] above zero the later ones bound the wait
/// for the agent's take, which ends on that bound only as the clock's readings advance. A restart that
/// [`recover`] ends held behind its bump, whether the bump's reply is unknown or the bump was refused as unsent,
/// hands its [`held_status`] over to the link's cell, dated at one more reading, or at the start where that
/// reading unwinds. A fresh acquisition whose sequence refuses with no retirement request and reruns hands over
/// the final status of that refusal the same way, with the report entry of what it observed (EARLY-END in
/// [`recover`](mod@super::recover)). A fresh acquisition whose sequence refuses with a request to retire hands
/// nothing over: the parked status of that request, dated the same way, comes back in [`Unbegun::requested`]
/// for the park to publish (REQUEST-PARK there). An end that builds none of these statuses, a held one with none
/// among them, reads the clock no further.
///
/// `recovery` is the volume's recovery status as the caller gives it, which `begin` does not reset: a caller
/// whose incarnation is one process gives `RecoveryStatus::NO_ATTEMPT` ([`Composition::recovery`]).
///
/// For a single-reach record, `begin` requires `single` to contain a mapped entry of the record's reach and
/// `C::TAKES_ADMITTED` to be `true`. A shared record requires `single == None` and `C::TAKES_ADMITTED == false`.
/// If `single` or `C::TAKES_ADMITTED` fails the record's requirements, `begin` returns
/// `Exit::Refused(Refusal::SingleReach(SingleReachCheck::Reach(record.reach)))` for `Role::Restart` and `Role::Fresh`.
/// For `Role::Standby` it returns [`Exit::Fault`] with [`UNSERVED`] and that check.
///
/// If the mapped entry names a volume other than the holder's, `begin` refuses `Role::Restart` and `Role::Fresh`
/// with `SpdkAttachError::Authority(AdmissionError::Binding)`.
/// Both refusals precede the peers' lookup, `vet`, the sequence's writes and the connect.
/// After `vet`, a refused `Fencer::try_single_reach` ends the role with the constructor's check, before the
/// sequence's writes.
///
/// Over a single-reach record, each of these refusals counts one refused attempt of the role's kind on `recovery`,
/// and [`Unbegun::unheld`] is the status `single_refused_status` returns.
///
/// A single-reach connect receives `Kept::Admission` for `Role::Fresh` and `Kept::Built` for `Role::Restart`.
/// If `connect` fails on `Kept::Admission`, `Role::Fresh` has already completed its bump.
///
/// A role read that fails ends [`Rerun::Records`], and one that unwinds ends [`Rerun::Unwound`], each with
/// no device touched. So does an unwind of the caller's own code ahead of the sequence: the reading of `now_us`
/// that dates the start, ahead of the `Starting` status, and behind that status a reading of the wait for the
/// take, the lookup of `instance`, which a restart role asks behind its reach check, and the vetting step. A
/// standby's takeover asks the lookup too, inside the arm, where its unwind is none of these: it leaves
/// through `begin`, as an unwind of the wait's other signals does ([`standby`]).
///
/// `vet` is the caller's vetting step. For a restart or fresh role whose record passed the reach check it is
/// called once, with the store client the sequence then reads and writes through and with the role, the volume
/// record and the shard record the role read returned, ahead of every write of the sequence and of its connect.
/// Where it returns a reason the incarnation ends [`Exit::Fault`] with [`UNVETTED`] and that reason, with no
/// write to the store, to the local record or to the hold and no device touched. Its reads go through the
/// sequence's own client, so they open no second store and raise the one watermark. A caller with nothing to
/// vet passes a closure that returns `Ok(())`.
///
/// A role read of `Role::Standby` or `Role::Unnamed` reaches [`standby`] only when the volume read returned `holder.volume` and the device fits the record's reach, ahead of
/// the lookup of the peers, the vetting step and the fencer, which are a restart's and a fresh
/// acquisition's: the branch builds the standby's fencer, unconnected (STANDBY-UNCONNECTED), and waits through
/// `waiting`, with the link and the run of `announce` and with `recovery`. The first reading of `now_us` dates
/// no attempt for that role: each takeover's attempt is dated on `waiting.now`. `begin`
/// drops the uncalled step, and the closures of `waiting`, as it returns: outside every unwind boundary, and
/// behind the tenure or the released driver where a takeover reached the device. A caller of this phase passes
/// a step and closures whose drops do not unwind, or lends ones that own nothing, as [`incarnate`] does. The
/// serving clock and the connect of `device` are another matter: an end of `begin` ahead of its sequence and of
/// the wait took no clock and built no fencer, and drops the clock, then the connect and then the admission of [`Single`], which were never
/// called, each inside an unwind boundary of its own, where a drop that unwinds changes that end's exit to
/// [`Rerun::Unwound`] and keeps its cause; [`recover`] and [`stand_by`] hold their ends to the same
/// (LENT-DROPS in [`super`]). A
/// takeover's
/// tenure returns as a sequence's does. A wait that ends ahead of a tenure returns the end [`stand_by`] gave:
/// its exit, which parks nowhere, its cause, its refusal's class and what its fencer released.
#[expect(
    clippy::too_many_arguments,
    reason = "the phase takes both gates, the announcement, the role's inputs, the record sources, the device, \
              the serving clock, the dated recovery status and the signals of a standby's wait"
)]
pub fn begin<'a, P, D, C, S, L, R, K, W, T, F>(
    (gate, enrolling, time): (&HostGate, &StandbyGate, &time_namespace::Source<'_>),
    announce: &Announce<'_>,
    (inputs, instance, execution, mut vet): (
        &Inputs,
        &dyn Fn(Host) -> Option<InstanceId>,
        Execution,
        impl FnMut(&mut Client<S, L>, Role, &VolumeRecord, &ShardRecord) -> Result<(), String>,
    ),
    sources: Sources<'_, S, L, R, K>,
    device: Device<'a, P, C>,
    clock: Box<dyn ServingClock>,
    (recovery, mut now_us): (&mut RecoveryStatus, impl FnMut() -> u64),
    waiting: Waiting<'_, W, T, F>,
) -> Begun<'a, P, D>
where
    P: Platform,
    D: Disk,
    C: Connect<D>,
    S: Store,
    L: WatermarkLog,
    R: HoldSource + HoldRecords,
    K: ControlPlane,
    W: FnMut(u64) -> bool,
    T: FnMut() -> u64,
    F: FnMut(ReservationKey) -> Result<LocalRecord, AdmissionError>,
{
    let (shard, holder) = (inputs.shard(), *inputs.holder());
    let (cell, tries) = (&announce.link.status, announce.tries.get());
    let Device {
        connect,
        arena,
        clock: steps,
        single,
    } = device;
    let unbegun = |ended: Box<Ended<'a, D>>, role: Option<Role>| {
        let Ended {
            exit,
            device,
            refusal,
            cause,
            ..
        } = *ended;
        Box::new(Unbegun {
            cause: cause.unwrap_or_else(|| Cause::Exit(exit.clone())),
            exit,
            refusal,
            device,
            role,
            parking: role.and_then(|role| Parking::behind(role, false)),
            foreign: false,
            unrepaired: None,
            unpublished: None,
            unheld: None,
            requested: None,
        })
    };
    let ended =
        |lent: Lent<'a, C>, exit, role| Begun::Ended(unbegun(unsequenced(lent, exit, None), role));
    let unused = |clock, connect, single: Option<Single<'a>>| -> Lent<'a, C> {
        (clock, connect, single.map(|single| single.admit))
    };
    // The clock and the lookup of `instance` are the caller's: an unwind of the reading that dates the start, of a
    // reading of the wait for the take or of the lookup ends the incarnation through its one exit, with no
    // device touched, as an unwind of the role read does.
    let unwound = |lent| ended(lent, Exit::Rerun(Rerun::Unwound), None);
    if let Err(refused) = time_namespace::check(time) {
        let exit = Exit::Rerun(Rerun::TimeNamespace);
        let cause = Some(Cause::TimeNamespace(refused));
        let lent = unused(clock, connect, single);
        return Begun::Ended(unbegun(unsequenced(lent, exit, cause), None));
    }
    let Ok(started) = contain(&mut now_us) else {
        return unwound(unused(clock, connect, single));
    };
    let starting = Status {
        ended: announce.ended,
        ..Status::idle(shard, holder.volume, announce.run, Phase::Starting)
    };
    if retried(tries, || cell.publish(starting)).is_err() {
        let fault = Exit::Fault(UNANNOUNCED.to_owned());
        return ended(unused(clock, connect, single), fault, None);
    }
    let bound = announce.taken_us.min(STATUS_US);
    while bound > 0 && cell.waiting() {
        match contain(&mut now_us) {
            Ok(now) if now.saturating_sub(started) < bound => std::thread::yield_now(),
            Ok(_) => break,
            Err(_) => return unwound(unused(clock, connect, single)),
        }
    }
    // The role read is the store's work: an unwind of the store or of its watermark log ends the incarnation
    // through its one exit, with no device touched.
    let surveyed = contain(|| survey(sources.client, shard, &holder));
    let (role, volume, record) = match surveyed {
        Ok(Ok(surveyed)) => surveyed,
        Ok(Err(_)) => {
            let rerun = Exit::Rerun(Rerun::Records);
            return ended(unused(clock, connect, single), rerun, None);
        }
        Err(_) => return unwound(unused(clock, connect, single)),
    };
    // A volume read that returned another volume's record is refused for every role.
    if volume.volume != holder.volume {
        let fault = Exit::Fault(MISREAD.to_owned());
        return ended(unused(clock, connect, single), fault, None);
    }
    let reach = single.as_ref().map_or(Reach::Shared, |single| {
        identity_reach(single.mapped.kind, single.mapped.pci)
    });
    // A single-reach record takes the mapped entry of its reach and a connector that takes the admission. A
    // shared record requires `single == None` and `C::TAKES_ADMITTED == false`.
    let lone = record.reach != Reach::Shared;
    let served = record.reach == reach && single.is_some() == lone && C::TAKES_ADMITTED == lone;
    let fenced = matches!(role, Role::Restart | Role::Fresh | Role::Standby { .. });
    let alone = lone && role == Role::Unnamed;
    let key = (&holder, shard, announce.run);
    // When `lone` is true, `recovery` counts a pre-sequence single-reach refusal as one refused attempt.
    let refused = |lent, check: SingleReachCheck, recovery: &mut RecoveryStatus| {
        let cause = Cause::Open(OpenReason::SingleReach(check.clone()));
        let exit = Exit::Refused(Refusal::SingleReach(check.clone()));
        let mut end = unbegun(unsequenced(lent, exit, Some(cause)), Some(role));
        // A `Shared` record can name a standby, and a parked entry keeps its host healthy and would hold back that
        // standby's takeover. Only a single-reach record publishes the refusal.
        if lone {
            let kind = match role {
                Role::Fresh => RecoveryKind::Fresh,
                _ => RecoveryKind::Restart,
            };
            let ahead = single_reach::Refused {
                check,
                recovery: None,
            };
            recovery.start(kind, started);
            let refusal = RecoveryRefusal::of_single_reach(&ahead, RecoveryNext::Stop);
            recovery.refuse(refusal);
            end.unheld = single_refused_status(key, &end.exit, recovery);
        }
        Begun::Ended(end)
    };
    if (fenced && !served) || alone {
        let check = SingleReachCheck::Reach(record.reach);
        let lent = unused(clock, connect, single);
        if let Role::Standby { .. } | Role::Unnamed = role {
            let fault = Exit::Fault(format!("{UNSERVED}: {check:?}"));
            return ended(lent, fault, Some(role));
        }
        return refused(lent, check, recovery);
    }
    // A mapped volume mismatch refuses `Role::Restart` and `Role::Fresh` before the sequence's first write.
    let held = |single: &Single<'_>| single.mapped.volume == holder.volume.as_str();
    if matches!(role, Role::Restart | Role::Fresh) && !single.as_ref().is_none_or(held) {
        let binding = SpdkAttachError::Authority(AdmissionError::Binding);
        let lent = unused(clock, connect, single);
        return refused(lent, SingleReachCheck::Attach(binding), recovery);
    }
    // A standby role runs no sequence of its own: it waits, and a nomination it accepts starts its takeover.
    if let Role::Standby { .. } | Role::Unnamed = role {
        let device = Device {
            connect,
            arena,
            clock: steps,
            single,
        };
        let records = (&mut *sources.client, sources.plane, &*sources.local);
        let mut settling = Settling::new(announce.unsettled);
        let published = (announce.link, announce.run, &mut settling);
        let selected = (inputs, instance, &mut vet as Vet<'_, S, L>);
        let gates = (gate, enrolling, time);
        return match standby(
            gates, published, selected, records, device, clock, recovery, waiting,
        ) {
            Ok(tenure) => Begun::Tenure { tenure, role },
            Err(end) => Begun::Ended(unbegun(end, Some(role))),
        };
    }
    // HOLD-UNDER-NAMED-SHARD: the two records of the role read decide whether its retired role is the refusal of
    // another shard's name on a volume that the shard record still names this host owner of, as its active one.
    let foreign = named_elsewhere(&holder, &record, &volume);
    // The peers are the restart sequence's: no other role's recovery reads them, and a restart role the reach
    // check refused runs no sequence. So only a restart role behind that check asks the caller's lookup, and a
    // lookup that unwinds ends that role alone.
    let peers = match role {
        Role::Restart => match contain(|| inputs::peers(&holder, &volume, instance)) {
            Ok(Some(peers)) => peers,
            Ok(None) => {
                let fault = Exit::Fault(MISREAD.to_owned());
                return ended(unused(clock, connect, single), fault, None);
            }
            Err(_) => return unwound(unused(clock, connect, single)),
        },
        Role::Fresh | Role::Retired | Role::Standby { .. } | Role::Unnamed => Vec::new(),
    };
    // The caller's vetting step stands behind the role read and the reach check and ahead of the sequence: it
    // reads through the client the sequence holds from here on, so a refusal is ahead of every write and of
    // the connect, and an unwind of it ends as an unwind of the lookup does.
    if matches!(role, Role::Restart | Role::Fresh) {
        let (client, read) = (&mut *sources.client, (&volume, &record));
        match contain(move || vet(client, role, read.0, read.1)) {
            Ok(Ok(())) => {}
            Ok(Err(reason)) => {
                let exit = Exit::Fault(format!("{UNVETTED}: {reason}"));
                return ended(unused(clock, connect, single), exit, Some(role));
            }
            Err(_) => return unwound(unused(clock, connect, single)),
        }
    }
    let (fencer, spare) = match single {
        Some(Single { mapped, admit }) if matches!(role, Role::Restart | Role::Fresh) => {
            match Fencer::try_single_reach(gate, &mapped, (connect, admit), arena) {
                Ok(fencer) => (fencer, None),
                Err((check, connect, admit)) => {
                    return refused((clock, connect, Some(admit)), check, recovery);
                }
            }
        }
        spare => (
            Fencer::new(gate, connect, inputs.limits(), arena, steps),
            spare.map(|single| single.admit),
        ),
    };
    let began = contain(|| steps.now_us()).ok().flatten();
    let fencer = fencer.dated(steps, began);
    let reached = Reached::of(&record, execution);
    let selected = (role, reached);
    let dated = (&mut *recovery, started);
    let Sources {
        client,
        local,
        plane,
        refusals,
    } = sources;
    let recovering = Status {
        ended: announce.ended,
        ..Status::idle(shard, holder.volume, announce.run, Phase::Recovering)
    };
    client.watch(Some(gaining(cell, recovering)));
    let sources = Sources {
        client: &mut *client,
        local,
        plane,
        refusals,
    };
    let recovered = recover(
        (gate, time),
        selected,
        (inputs, &peers),
        sources,
        fencer,
        clock,
        dated,
    );
    client.watch(None);
    match recovered {
        Recovery::Tenure(tenure) => Begun::Tenure { tenure, role },
        Recovery::Ended(end) => {
            let Ended {
                exit,
                device,
                refusal,
                cause,
                bumped,
            } = *discarded(spare, end);
            // The reading that dates a final status is taken for an end that hands one over alone, inside an
            // unwind boundary of its own: what the fencer released stays with this end whatever the clock does.
            // Whether an end hands a status over does not turn on the reading, which dates the recovery part
            // alone, so that is decided at the start's time first: a held end with no status to hand over, and
            // every other end that builds no status, read no clock here.
            let status_at = |at| {
                held_status(key, &exit, recovery, at)
                    .or_else(|| fresh_rerun_status(key, &exit, recovery, at))
            };
            let last = status_at(started)
                .map(|_| contain(&mut now_us).unwrap_or(started))
                .and_then(status_at);
            // The parked status of a fresh request to retire is dated the same way, at one reading of its own,
            // and handed over by nothing here: the park behind this end publishes it. Whether this end builds it
            // is judged first, with no status built: the acquisition is a fresh one (`fresh`), and the exit and
            // the refused fresh attempt are a request's (`fresh_request`). A fresh acquisition is a role read of
            // `Role::Fresh`, or a restart role's resumed first acquisition, whose end holds a fresh sequence's
            // cause. A resume that held ahead of its bump holds such a cause as well and asks no retirement: the
            // exit of its hold is a rerun or a refusal, never a request (`fresh_class`). So the resumed attempt
            // that refused with a flip target is the one end that the cause adds to the role. Every other request
            // of a restart role goes to the caller's intake (RETIRE-HANDED), and none goes both ways: `incarnate`
            // hands over no request whose status stands here. The reading stands behind that judgment, and the
            // status is built once, at the reading, or at the start where it unwinds. A refusal behind a command
            // that passed its deadline holds its cause under `Cause::Late` (DEADLINE-NAMED in `cause`), so the
            // fresh cause is read through that one wrapper.
            let fresh = role == Role::Fresh
                || matches!(&cause, Some(Cause::Fresh(_)))
                || matches!(&cause, Some(Cause::Late(inner)) if matches!(**inner, Cause::Fresh(_)));
            let requested = (fresh && fresh_request(&exit, recovery))
                .then(|| contain(&mut now_us).unwrap_or(started))
                .and_then(|at| fresh_request_status(key, &exit, recovery, at));
            // STOP-BEFORE-WAIT: this end reads no record behind its sequence, so what the fencer released
            // reaches the caller's stop behind no store request. A restart can meet another shard's name that
            // landed behind the role read, at one of its own reads of the volume's record; `foreign` is the role
            // read's alone, and the park behind this end judges one role read of its own for that name.
            let unheld = unheld_status(key, &exit, recovery);
            let unheld = unheld.or_else(|| single_refused_status(key, &exit, recovery));
            let unrepaired = uncompletable_status(key, &exit, recovery);
            Begun::Ended(Box::new(Unbegun {
                cause: cause.unwrap_or_else(|| Cause::Exit(exit.clone())),
                exit,
                refusal,
                device,
                role: Some(role),
                parking: Parking::behind(role, bumped),
                foreign,
                unrepaired,
                unpublished: last.and_then(|status| hand_over(cell, status, tries).err()),
                unheld,
                requested,
            }))
        }
        // `recover` returns `Recovery::Waits` for `Role::Standby` and `Role::Unnamed` alone, and the branch
        // above returned for both.
        Recovery::Waits => unreachable!("a waiting role reached the sequence of begin"),
    }
}

/// The entry copies the last attempt recorded by `recovery`.
fn single_refused_status(
    (holder, shard, run): (&Holder, Shard, Run),
    exit: &Exit,
    recovery: &RecoveryStatus,
) -> Option<Status> {
    #[cfg(test)]
    if SILENT.get() {
        return None;
    }
    let Exit::Refused(Refusal::SingleReach(_)) = exit else {
        return None;
    };
    let entry = VolumeEntry {
        role: Some(RecordedRole::Owner),
        recovery: RecoveryPart {
            age_us: None,
            ..recovery.recovery(0)
        },
        ..VolumeEntry::unobserved(holder.volume, shard)
    };
    let status = Status {
        entry: Some(entry),
        ..Status::idle(shard, holder.volume, run, Phase::Parked)
    };
    Some(status.parked(exit))
}

/// HOLD-UNDER-NAMED-SHARD: whether `volume`, the record of `holder`'s volume, names another shard than `record`'s
/// while `record` names `holder`'s host owner and that volume active. A host that reads such a pair refuses the
/// volume and knows why, so a park publishes a parked status behind it: from its start where the role read
/// returned the pair ([`Unbegun::foreign`]), and, where it began with no parked status behind an end of [`begin`],
/// from the first of its own role reads, where that read returns the pair
/// ([`parked`]).
fn named_elsewhere(holder: &Holder, record: &ShardRecord, volume: &VolumeRecord) -> bool {
    (record.owner, record.active, volume.volume) == (holder.host, holder.volume, holder.volume)
        && volume_state(record, volume) == Err(VolumeMismatch::ForeignShard)
}

/// The standby branch of [`begin`]: the wait of a host the records name standby or in no role and the takeover a nomination
/// it accepts starts, through [`stand_by`]. It builds the standby's fencer over `device` with the connect
/// uncalled and hands it to the arm, so the wait holds no device and the first device step follows a takeover's
/// acknowledged write (STANDBY-UNCONNECTED). The signals of the wait are the stop flag, the view period, the
/// witness clock and the window of `waiting`; the status cell of `link`, which takes the wait's statuses; the
/// inbox of `link`, whose latest nomination each view period takes ([`Inbox::nomination`](super::link::Inbox));
/// `run`, which those statuses carry; and `recovery`, on which each takeover the arm runs is one attempt.
/// `local` reads the record `waiting.persist` makes durable, as [`stand_by`] states. Each time the wait takes a
/// nomination from the inbox it discards the other messages the inbox then holds, as
/// [`Inbox::nomination`](super::link::Inbox::nomination) states. A message queued behind the wait's last such
/// take stays in the inbox. The serving duties of a tenure the takeover acquires drain it where they hold the
/// link ([`Serving::status_us`]); duties with no link never read the inbox, and the message stays there.
///
/// The arm contains its takeover and its role reads. It calls the wait's other signals outside its unwind
/// boundary, and only while its fencer holds no disk: an unwind of the view period, of the witness clock, of
/// the persist step, of a store request of the enrollment or of the lookup a takeover asks leaves through
/// this function with nothing connected.
///
/// Each call starts a new wait: a witness the arm took and did not act on, and the reading its last status was
/// published at, do not carry into the next call.
///
/// The branch publishes no `Starting` status and reads no role ahead of the arm's own role reads: [`begin`]
/// does both and calls it for a role read of `Role::Standby` or `Role::Unnamed`. A caller that steps a wait one view
/// period a call enters it for each period behind the one its [`begin`] ended in, with a period signal that
/// sets the stop flag behind the period it runs.
///
/// Returns what [`stand_by`] returns: the tenure of a takeover that acquired one, or the wait's end with its
/// exit, its cause and what the fencer released. The branch builds its fencer first, so the clock and the
/// connect of `device` drop as [`stand_by`] states; the closures of `waiting` drop outside every unwind
/// boundary and without unwinding (LENT-DROPS in [`super`]).
///
/// A `device` with `single`, or with a connect that takes an admission, ends the branch [`Exit::Fault`] with
/// [`UNSERVED`].
#[expect(
    clippy::too_many_arguments,
    reason = "the branch takes both gates, the link and the run, the standby's inputs, its two record sources, \
              the device, the serving clock, the recovery status and the signals of the wait"
)]
pub fn standby<'a, P, D, C, S, L, R, K, W, T, F>(
    (gate, enrolling, time): (&HostGate, &StandbyGate, &time_namespace::Source<'_>),
    (link, run, settling): (&Link, Run, &mut Settling),
    (inputs, instance, vet): Selected<'_, S, L>,
    (client, plane, local): (&mut Client<S, L>, &mut K, &R),
    device: Device<'a, P, C>,
    clock: Box<dyn ServingClock>,
    recovery: &mut RecoveryStatus,
    waiting: Waiting<'_, W, T, F>,
) -> Result<Box<Tenure<'a, P, D>>, Box<Ended<'a, D>>>
where
    P: Platform,
    D: Disk,
    C: Connect<D>,
    S: Store,
    L: WatermarkLog,
    R: LocalSource,
    K: ControlPlane,
    W: FnMut(u64) -> bool,
    T: FnMut() -> u64,
    F: FnMut(ReservationKey) -> Result<LocalRecord, AdmissionError>,
{
    let Device {
        connect,
        arena,
        clock: steps,
        single,
    } = device;
    if single.is_some() || C::TAKES_ADMITTED {
        let lent = (clock, connect, single.map(|single| single.admit));
        return Err(unsequenced(lent, Exit::Fault(UNSERVED.to_owned()), None));
    }
    let fencer = Fencer::new(gate, connect, inputs.limits(), arena, steps);
    #[cfg(test)]
    let fencer = early(fencer);
    let Waiting {
        stop,
        period,
        now,
        window_us,
        persist,
        attached,
    } = waiting;
    let signals = Signals {
        stop,
        period,
        nominations: || link.inbox.nomination(),
        now,
        status: &link.status,
        run,
        window_us,
        recovery,
        settling,
    };
    stand_by(
        (gate, enrolling, time),
        (inputs, instance, vet),
        (client, plane),
        local,
        (persist, attached),
        fencer,
        clock,
        signals,
    )
}

/// `fencer` with its device started when [`EARLY`] is set: a test build's plant of a standby whose fencer
/// connected ahead of its wait.
#[cfg(test)]
fn early<'a, P, D, C>(mut fencer: Fencer<'a, P, D, C>) -> Fencer<'a, P, D, C>
where
    P: Platform,
    D: Disk,
    C: Connect<D>,
{
    if EARLY.get() {
        let _ = crate::failover::takeover::Device::start(&mut fencer);
    }
    fencer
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
    /// A volume that did not quiesce within the caller's patience or whose drain unwound, with the progress of
    /// its last close: `None` where the drain unwound before a close returned. The driver behind it may be the
    /// one whose call unwound, so the incarnation calls it no further.
    Volume {
        kept: Box<(Volume<'s, 'a, P, D>, Option<QuiesceProgress>)>,
        transport: T,
    },
    /// An owner that refused to shut down, with its blockers. The owner holds the transport.
    Owner(Box<(Owner<'s, 'a, 'm, P, D, T>, Blockers)>),
    /// The transport alone, of an incarnation whose connect never ran and whose exit parks. A fencer that
    /// released no disk says nothing of the device behind the transport its caller built, and a parked process
    /// holds no device, so the caller's stop takes the transport ahead of the park, and stops with it a
    /// controller that the caller's stage attached ahead of the records and no connect took: the withheld
    /// attach reset and connected that controller (WITHHELD of `storage::device::spdk::withheld`), and the
    /// stop disables it again. The stop's `Ok` covers the transport's device and that controller of the stage;
    /// no connect ran, so none kept another.
    Transport(T),
    /// The transport alone, of an incarnation whose connect ran and returned an attach error
    /// ([`Release::Refused`]), on an exit that parks and on one that does not. The fencer released no disk,
    /// and the connect closure retains custody of any controller that its partial attach left attached
    /// ([`Connected`](super::fencer::Connected)): the caller's stop settles or proves that controller, and its
    /// `Ok` covers it beside the transport's device. Where the caller's stage attached its controller ahead of
    /// the records and the connect refused ahead of its take of it, that controller is still the stage's: the
    /// stop stops it as under [`Held::Transport`], and its `Ok` covers it too.
    Refused(T),
    /// What is left of a custody whose consuming release unwound. A volume's release behind a drain that quiesced
    /// and an owner's last shutdown close and poll the driver once more, and an unwind there drops the volume or
    /// the owner in its frame, the driver with it. The transport is here where a volume's release unwound, and
    /// `None` where an owner's shutdown did, since the owner held it. The incarnation ends [`Rerun::Unwound`],
    /// which does not park, and calls no driver behind the unwind; the stop proves what it can of a device it
    /// was not handed.
    Unwound(Option<T>),
}

impl<'s, 'a, 'm, P: Platform, D: Disk, T> Held<'s, 'a, 'm, P, D, T> {
    /// The custody a shut-down owner leaves: its driver and its transport.
    fn shut(shutdown: Shutdown<'s, P, D, T>) -> Self {
        let Shutdown {
            disk, transport, ..
        } = shutdown;
        Self::Driver { disk, transport }
    }

    /// The custody a teardown leaves: the driver of an owner that shut down, the owner that refused, or nothing
    /// of an owner whose last shutdown unwound (`None`).
    fn torn(torn: Option<Teardown<'s, 'a, 'm, P, D, T>>) -> Self {
        torn.map_or(Self::Unwound(None), |torn| {
            torn.map_or_else(Self::Owner, Self::shut)
        })
    }

    /// The exit of an incarnation that leaves this custody: [`Rerun::Unwound`] where its release unwound, and
    /// `exit` otherwise. The match names every custody, so a later one fails to compile here until it is given
    /// its exit.
    fn ending(&self, exit: Exit) -> Exit {
        match self {
            Self::Unwound(_) => Exit::Rerun(Rerun::Unwound),
            Self::Driver { .. }
            | Self::Table { .. }
            | Self::Volume { .. }
            | Self::Owner(_)
            | Self::Transport(_)
            | Self::Refused(_) => exit,
        }
    }
}

/// [`teardown`] inside an unwind boundary. A teardown contains its close, its clock readings and its polls, and
/// leaves one driver call unguarded, the volume's release in the owner's last shutdown; an unwind there drops
/// the owner in its frame, with its volume, its driver and its transport. `None` is that end.
fn torn_down<'s, 'a, 'm, P, D, T>(
    gate: &HostGate,
    owner: Owner<'s, 'a, 'm, P, D, T>,
    now_us: impl FnMut() -> u64,
    patience_us: u64,
) -> Option<Teardown<'s, 'a, 'm, P, D, T>>
where
    P: Platform,
    D: Disk,
    T: Datagrams<'a>,
{
    contain(|| teardown(gate, owner, now_us, patience_us)).ok()
}

/// What the one cold fallback of a bring-up that ended short of `Live` came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fell {
    Back(Fallback),
    /// [`fall_back`] unwound. Whether its clear committed is unknown, and the attempt is not repeated.
    Unwound,
}

/// A bring-up that ended short of `Live`, settled.
#[must_use = "the custody is the caller's to stop, and the unpublished status the supervisor's to hand over"]
pub struct Settled<'s, 'a, 'm, P: Platform, D: Disk, T> {
    /// The bring-up's exit, or [`Rerun::Unwound`] where the fallback or the custody's release unwound.
    /// Where the fallback found a warm bring-up at the bound of held warm ends, it is that bring-up's park
    /// (`Refusal::WarmLoad`, HELD-WARM-PARK in [`fallback`](super::fallback)).
    pub exit: Exit,
    pub cause: Cause,
    pub fallback: Fell,
    /// The final status whose hand-over failed on every try, for the supervisor's hand-over.
    pub unpublished: Option<Box<Status>>,
    /// The parked status of the bring-up's request to retire ([`Unbrought::requested`]), for the park behind
    /// this end to publish: `None` where the bring-up built none and where `exit` is no longer the request.
    pub requested: Option<Status>,
    pub held: Held<'s, 'a, 'm, P, D, T>,
}

/// Ends a bring-up that stopped short of `Live`: calls [`fall_back`] once inside an unwind boundary, hands the
/// final status that is left unpublished over to `cell` in up to `tries` tries, and releases the custody down to
/// its driver, an owner through [`teardown`] and a volume through its close, each bounded by `patience_us` on
/// `now_us`: a drain ends on that bound only as the readings of `now_us` advance inside the call, so a clock that
/// stands still never ends one. `refused` is the caller's value, which the fallback takes as [`fall_back`]
/// states: the checkpoint the bring-up's load was given, from a source other than the read the fallback's drop
/// conditions on, and `None` for a load that was given none. A fallback that unwinds ends [`Rerun::Unwound`]
/// and hands nothing over. A
/// drain that an unwind ends inside a volume's wait for its terminals leaves the controller enabled, with no
/// stop asked of its driver and every buffer held. The
/// release's last driver call, the one that consumes a quiesced volume or shuts the owner down, runs inside an
/// unwind boundary too: an unwind there ends [`Rerun::Unwound`] with [`Held::Unwound`], the custody dropped in
/// the frame that unwound. The parked status of a request to retire ([`Unbrought::requested`]) comes back only
/// where the settled exit is still that request, a request to retire at the target the status names: a release
/// that unwound ends the incarnation [`Rerun::Unwound`], which does not park, and a request at another target is
/// not the one the status was built for. A caller
/// that steps its bring-up one turn a call builds the value this function takes with `serve::ended_short`, from
/// the owner its last turn left short and that turn's exit.
///
/// The cause is the one the bring-up returned ([`Unbrought::cause`]), or else the exit of a fault or of a custody
/// that holds the bare driver, the metadata outcome of a volume in custody, and the open reason of an owner in
/// custody, each read before the release. A bring-up whose own turn unwound names no open reason: its cause is
/// that unwinding, whatever its custody reads and whatever exit the fallback leaves it.
pub fn settle<'s, 'a, 'm, P, D, T, S, L>(
    gate: &HostGate,
    mut unbrought: Box<Unbrought<'s, 'a, 'm, P, D, T>>,
    client: &mut Client<S, L>,
    refused: Option<NamedCheckpoint>,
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
    // A bring-up whose own turn unwound names no open reason: its cause is that unwinding, whatever the
    // volume's metadata reads at the unwind and whatever exit the fallback leaves.
    let unwound = matches!(unbrought.exit, Exit::Rerun(Rerun::Unwound));
    let by_exit = matches!(unbrought.exit, Exit::Rerun(Rerun::Unwound | Rerun::Cleared));
    let fallen = contain(|| fall_back(gate, &mut unbrought, client, refused, recovery));
    if fallen.is_err() {
        unbrought.exit = Exit::Rerun(Rerun::Unwound);
        unbrought.unpublished = None;
    }
    let Unbrought {
        exit,
        custody,
        unpublished,
        cause,
        requested,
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
        _ if unwound => Cause::Exit(Exit::Rerun(Rerun::Unwound)),
        _ if by_exit => Cause::Exit(exit.clone()),
        (_, Custody::Volume { volume, .. }) => {
            Cause::Open(OpenReason::Metadata(volume.metadata_outcome()))
        }
        (_, Custody::Owner(owner)) => Cause::Open(owner.open_reason()),
    });
    let held = released(gate, custody, now_us, patience_us);
    let exit = held.ending(exit);
    Settled {
        requested: requested
            .filter(|status| matches!(exit, Exit::Retire(target) if status.target == Some(target))),
        exit,
        cause,
        fallback: fallen.map_or(Fell::Unwound, Fell::Back),
        unpublished,
        held,
    }
}

/// The custody of a bring-up that ended short of `Live`, released down to its driver where its owner shut down or
/// its volume quiesced within `patience_us`. The volume's consuming release closes and polls the driver once
/// more, so it runs only behind a drain that returned with its last close quiesced, and inside an unwind
/// boundary of its own: an unwind there drops the volume and its driver in that frame and leaves
/// [`Held::Unwound`] with the transport, as an owner's last shutdown that unwinds leaves it with none. A drain
/// that ran out of patience or that unwound, in a clock reading, a close or a poll, hands the
/// same volume back with no further driver call: a driver whose call unwound is not entered again.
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
        Custody::Owner(owner) => Held::torn(torn_down(gate, *owner, now_us, patience_us)),
        Custody::Volume {
            mut volume,
            transport,
        } => {
            let mut out = Vec::with_capacity(16);
            // The progress of the last close that returned, which outlives an unwind of the drain.
            let mut closed = None;
            let drained = contain(|| {
                let closed_at = now_us();
                loop {
                    let progress = volume.close_for_terminals();
                    let quiesced = matches!(progress, QuiesceProgress::Quiesced(_));
                    closed = Some(progress);
                    if quiesced {
                        break true;
                    }
                    let now = now_us();
                    if now.saturating_sub(closed_at) > patience_us {
                        break false;
                    }
                    let _ = volume.poll_storage(now, &mut out);
                    out.clear();
                }
            });
            if !matches!(drained, Ok(true)) {
                let kept = Box::new((*volume, closed));
                return Held::Volume { kept, transport };
            }
            match contain(|| volume.release_driver()) {
                Ok(Ok((_, disk))) => Held::Driver { disk, transport },
                Ok(Err(kept)) => {
                    let (volume, progress) = *kept;
                    let kept = Box::new((volume, Some(progress)));
                    Held::Volume { kept, transport }
                }
                Err(_) => Held::Unwound(Some(transport)),
            }
        }
    }
}

/// What the capture policy of a tenure takes beside its configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PassShape {
    /// The most units of one pass command ([`CapturePolicy::in_runs`]).
    pub run_units: u32,
    /// The slots that one walk turn visits ([`CapturePolicy::walking`]).
    pub walk_slots: u32,
    /// [`CapturePolicy::deferring`].
    pub defer_blocks: u64,
    /// [`CapturePolicy::spreading`].
    pub spread_unit_ns: u64,
}

impl PassShape {
    pub(super) fn shapes(self, policy: CapturePolicy) -> Result<CapturePolicy, CaptureError> {
        let policy = policy.in_runs(self.run_units)?.walking(self.walk_slots)?;
        let policy = policy.deferring(self.defer_blocks);
        Ok(policy.spreading(self.spread_unit_ns))
    }
}

/// What a serving tenure's duties are built from. Each builder's inputs are an option: the duties take a builder
/// exactly where the caller gave its inputs.
pub struct Serving {
    /// Lists the own volume's attachments for the duties' polls; with `None` every poll carries no listing.
    pub plane: Option<Plane>,
    pub bounds: SuffixBounds,
    pub periods: Periods,
    /// The capture policy's configuration, the capture's own headroom (`Duties::capturing`) and the shape of the
    /// tenure's passes. The policy's side list is charged to the engine budget ([`Composition::budget`]), and its
    /// time ceiling starts at the turn clock's reading behind the lane's start.
    pub capture: Option<(CaptureConfig, EngineBudget, PassShape)>,
    /// The cap of a roll at the tenure's bound (`Duties::rolling`).
    ///
    /// The tuple stores the roll cap and the `least_us` of `Duties::rolling` in microseconds.
    pub roll: Option<(Deadline, u64)>,
    pub spaced: bool,
    /// The key planned requests are sealed under and the cap of each requested exit (`Duties::requesting`). A
    /// request drains only under a capture policy: without `capture` an accepted request resumes before any
    /// drain stage.
    pub requests: Option<(RequestKey, Deadline)>,
    /// The status period of the tenure's publications to the incarnation's link (`Duties::linked`). The link
    /// builder also drains the link's inbox, so the request intake and the peers' read times depend on it, and
    /// without it the agent sees for the whole tenure the last status published ahead of it: the `Starting`
    /// status, or the last status of the wait behind a standby's takeover. Duties with no link have no
    /// ending status either: a park behind such a tenure publishes the `Starting` status as parked, with the
    /// exit's label and no entry or target.
    pub status_us: Option<u64>,
    /// The duties run the start admission of each planned same-host restart under `next_start`
    /// (`Duties::composing`). A request intake requires `next_start`.
    pub next_start: Option<Box<dyn super::duties::Composes>>,
}

/// A started lane and the duties built over it, in the two places their caller keeps outside the build's unwind
/// boundary: the lane until [`Duties::over`] takes it, and the duties, which hold the lane, from then on.
type Building<'b, 'l, S, L, P> = (
    &'b mut Option<Lane<'l, S, L, P>>,
    &'b mut Option<Duties<'l, S, L, P>>,
);

fn handed_label(role: Role, ended: Option<Label>) -> Option<Label> {
    ended.filter(|_| !matches!(role, Role::Standby { .. } | Role::Unnamed))
}

fn unserved(
    serving: &Serving,
    (bounds, request_us): (&Bounds, Option<u64>),
    mut engine: EngineBudget,
    (arena, indexed): (bool, bool),
) -> Result<usize, Exit> {
    if serving.periods.within(bounds).is_err() {
        return Err(Exit::Fault(UNWINDOWED.to_owned()));
    }
    let stated_us = serving.periods.store_deadline_us();
    if let Some(request_us) = request_us.filter(|us| *us > stated_us) {
        return Err(Exit::Fault(format!(
            "{UNBOUNDED}: request_us={request_us} store_deadline_us={stated_us}"
        )));
    }
    if let Err(refused) = serving.bounds.admitted() {
        return Err(Exit::Fault(format!("suffix {refused:?}")));
    }
    if serving.next_start.is_none() && serving.requests.is_some() {
        return Err(Exit::Fault(UNCOMPOSED.to_owned()));
    }
    let Some((config, headroom, shape)) = serving.capture else {
        return CaptureRefusal::of_arena(arena).map_or(Ok(0), |refused| Err(uncaptured(refused)));
    };
    let ahead = engine.used();
    let policy = CapturePolicy::new(config, 0, &mut engine)
        .and_then(|policy| shape.shapes(policy))
        .map_err(uncaptured)?;
    let refused = CaptureRefusal::of(&policy, headroom, (arena, indexed));
    refused.map_or(Ok(engine.used().saturating_sub(ahead)), |refused| {
        Err(uncaptured(refused))
    })
}

fn uncaptured(refused: impl fmt::Debug) -> Exit {
    Exit::Fault(format!("capture {refused:?}"))
}

/// Builds the duties of one serving tenure over the lane `started` holds into `built`, through [`Duties::over`]
/// and each builder `serving` holds inputs for (FOUR-BUILDERS). The link builder takes the incarnation's link, run
/// and recovery status. `budget` is the engine budget the capture policy's side list is charged to, and `now_us`
/// is the turn clock's reading the policy starts at.
///
/// Every builder works on the lane and the duties where the caller keeps them and owns neither. So a builder that
/// unwinds, like one that refuses, leaves the lane started in one of the two places: in `started` until the
/// duties took it, and from then on inside the duties in `built`, as far as they stand. The caller ends that lane
/// behind its stop, so the lane's client returns.
fn dutied<'l, S, L, P>(
    gates: (&HostGate, StandbyGate),
    (started, built): Building<'_, 'l, S, L, P>,
    records: Records<'l>,
    serving: Serving,
    (link, run, recovery, ended): (&'l Link, Run, RecoveryStatus, Option<Label>),
    (budget, spare, now_us): (&mut EngineBudget, Cut, u64),
) -> Result<(), Exit>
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
        spaced,
        requests,
        status_us,
        next_start,
    } = serving;
    let duties = built.insert(Duties::over(
        gates, started, records, plane, bounds, periods,
    ));
    if let Some((config, headroom, shape)) = capture {
        // The engine budget retains its original value if policy creation or installation fails.
        let mut charged = *budget;
        let policy = CapturePolicy::new(config, now_us.saturating_mul(1_000), &mut charged)
            .and_then(|policy| shape.shapes(policy))
            .map_err(uncaptured)?;
        duties
            .set_capturing(policy, headroom, spare)
            .map_err(uncaptured)?;
        *budget = charged;
    }
    if let Some((deadline, least_us)) = roll {
        duties.set_rolling(deadline, least_us);
        if spaced {
            duties.set_spaced();
        }
    }
    if let Some((key, deadline)) = requests {
        duties.set_requesting(key, deadline);
    }
    if let Some(next) = next_start {
        duties.set_composing(next);
    }
    if let Some(status_us) = status_us {
        duties.set_linked(Linked {
            link,
            run,
            status_us,
            recovery: Some(recovery),
            ended,
        });
    }
    Ok(())
}

/// What one incarnation runs over: its run and link, the records and the store it recovers through, the device it
/// fences and attaches, and what it serves with.
pub struct Composition<'r, 's, 'a, 'm, 'l, P: Platform, C, T, S: Store, L: WatermarkLog, R, K> {
    pub announce: Announce<'l>,
    pub inputs: &'r Inputs,
    /// The verified instance of each standby host the caller expects on the volume, as `inputs::peers` and the
    /// duties' polls take it.
    pub instance: &'l dyn Fn(Host) -> Option<InstanceId>,
    /// [`recover`] checks single-reach records against `execution`.
    pub execution: Execution,
    pub client: Client<S, L>,
    pub local: &'r mut R,
    pub state: &'r Path,
    pub plane: &'r mut K,
    pub refusals: &'r mut Refusals,
    pub device: Device<'a, P, C>,
    /// The tenure's serving clock.
    pub clock: Box<dyn ServingClock>,
    /// The volume's recovery status. An incarnation starts from the value its caller gives and does not reset
    /// it: a caller whose incarnation is one process gives `RecoveryStatus::NO_ATTEMPT`, so the attempts a
    /// status counts are this incarnation's own.
    pub recovery: &'r mut RecoveryStatus,
    pub attachment: Attachment<'s, P>,
    pub endpoint: Endpoint<'r, 'm, 'a, T>,
    /// The engine budget the volume's attach, the owner and the capture policy charge.
    pub budget: &'r mut EngineBudget,
    pub serving: Serving,
    /// Ends a standby's wait, a bring-up, a serving tenure and a park when set. The sequence reads no stop. A
    /// standby's wait reads the flag between the calls of its view period and ends [`Exit::Stopped`]. During the
    /// bring-up a
    /// set flag withdraws the attachment's storage once, at a reading of the turn clock behind the storage's
    /// issue, which is how [`bring_up`] is stopped; a caller with a stop condition of its own withdraws the
    /// storage from its `now_us` in those readings. Behind the call of `lane`, which marks the owner `Live`, the
    /// flag ends the tenure, and a withdrawal would withhold a serving owner's storage.
    pub stop: &'r AtomicBool,
    /// The clock a nomination's expiry is read against while a standby or unnamed role waits: the observer's
    /// `CLOCK_BOOTTIME` in microseconds ([`Waiting::now`]). A takeover's attempt is dated at its reading and
    /// aged on `now_us`, so it reads the turn clock's timeline, in its epoch and its unit. No other role reads
    /// it.
    pub witness_us: &'r mut dyn FnMut() -> u64,
    /// The detector window a standby or unnamed role's wait is told, in microseconds ([`Waiting::window_us`]). No other
    /// role reads it.
    pub window_us: u64,
    /// Makes the host's local record durable for the enrollment of a standby or unnamed role's wait
    /// ([`Waiting::persist`]); `local` reads the record it wrote. No other role calls it.
    pub persist: &'r mut dyn FnMut(ReservationKey) -> Result<LocalRecord, AdmissionError>,
    /// `attached` checks the volume named by `inputs`. It returns true when a complete read shows this host the
    /// block device or the NVMe controller whose identity is that volume's, and false when the read fails or
    /// shows no such device. Standby enrollment requires `attached` to return true ([`stand_by`]).
    pub attached: &'r mut dyn FnMut() -> bool,
    /// Takes the tenure's recovery line, as [`serve`] writes it, on the owner's thread. Whatever the writer
    /// reaches, the caller passes one that never blocks, in its call, in the drop of what it answers or in
    /// the drop of the payload of an unwind of either, as [`Composition::opens`] states for its own writer;
    /// for a writer that reaches a descriptor of the process the caller owes the signals' dispositions that
    /// field names as well.
    pub record: &'r mut dyn std::io::Write,
    /// Takes the line of a bring-up held on a clock refusal, as [`Handover::sink`] states, on the owner's
    /// thread. Whatever the writer reaches, the caller passes one that never blocks, in its call, in the drop
    /// of what it answers or in the drop of the payload of an unwind of either, as [`Composition::opens`]
    /// states for its own writer; for a writer that reaches a descriptor of the process the caller owes the
    /// signals' dispositions that field names as well.
    ///
    /// Before reading the role, [`incarnate`] calls `write` once on the writer with the refusal record from
    /// [`Platform::lock_program`]:
    ///
    /// ```text
    /// line=program-unlocked shard=<s> volume=<id> pid=<pid> incarnation=<n> step=<maps|lock> errno=<code> locked=<bytes> unlocked=<bytes|unread> memlock_soft=<bytes|unlimited|unread> memlock_hard=<bytes|unlimited|unread>
    /// ```
    ///
    /// Behind a restart or a fresh acquisition of this incarnation whose connect returned a driver,
    /// [`incarnate`] calls `write` once with [`RecoveryStatus::connect_us`] in seconds, six decimals:
    ///
    /// ```text
    /// line=connect-wait shard=<s> volume=<id> pid=<pid> incarnation=<n> wait_s=<seconds>.<microseconds>
    /// ```
    ///
    /// Where the park of HELD-WARM-PARK (in [`fallback`](super::fallback)) begins, [`incarnate`] calls `write`
    /// once, behind the caller's stop that returned `Ok` and ahead of the park's first reading of the stop
    /// request and its first role read. That park publishes no status, so this line alone says that the custody
    /// of the start passed its stop and that the process stands parked. Behind a bring-up whose turn unwound the
    /// line ends ` cycle=unproven`: a store call can stand behind that unwinding that no tally counted
    /// (CYCLE-NEEDS-PROOF in [`turns`](super::turns)), and that park reads no role ([`incarnate`]).
    ///
    /// ```text
    /// line=held-warm-park shard=<s> volume=<id> pid=<pid> incarnation=<n>[ cycle=unproven]
    /// ```
    pub sink: &'r mut dyn std::io::Write,
    /// Takes the open line, one for each open (ONE-LINE), offered whole with its line feed in one `write` call
    /// directly ahead of the call of `opened`:
    ///
    /// ```text
    /// open volume=<id> incarnation=<n> opened warm|cold|fresh tenure=<g>.<a>
    /// open volume=<id> incarnation=<n> refused <cause>[ file=<path>]
    /// ```
    ///
    /// `<path>` is the file under `state` whose write a [`Cause`] reports ([`Cause::file`]).
    /// `<n>` is the incarnation of [`Announce::run`]. `<g>.<a>` is the `(g, a)` the tenure serves at, the pair a
    /// client's session carries: the shard's generation and the activated epoch of the tenure's attempt, twice
    /// the attempt counter. `<cause>` is the [`Cause`] as it prints: its first word, the text ahead of the first
    /// space, is the refusal's code (ONE-CODE of [`cause`](super::cause)). A wrapper that `OpenReason` codes
    /// transparently prints its inner value's code there and adds none of its own; the fields and the text a
    /// code carries follow behind a space. A line feed or a carriage return inside a cause's text is written as
    /// a space, so an open is one line.
    ///
    /// The line is offered once and the driver calls no flush: a writer that answers an error or `Interrupted`,
    /// that takes a part of the line or that unwinds is offered it no second time, the incarnation goes on,
    /// `opened` is still told, and the result carries the open. What the writer answered stays with the writer:
    /// the driver returns none of it and `Write` keeps no record of an answer, so a caller that must know
    /// whether a line was taken passes a writer that records its own answers in state the caller shares with
    /// it; a handoff that took a line has not delivered it. A part the writer took stands without its line
    /// feed, and the next write to the same writer joins it, so the caller passes a writer that takes a line
    /// whole or takes nothing; a fixed buffer that takes what fits, as a slice or a cursor over one does, is no
    /// such writer, and neither is a regular file, which takes the bytes that fit below the file size limit.
    /// The driver calls no flush and holds the writer for the whole call: a writer that keeps the line in a
    /// buffer of its own shows it when that buffer is passed on, which nothing of the driver brings about, so
    /// a line that is to show at its open needs a writer that passes each write on as it takes it.
    ///
    /// The write runs on the owner's thread: for an accepted open with the owner `Live`, ahead of its first
    /// serving turn, and for a refused open ahead of the caller's stop of the custody. So the caller passes a
    /// writer that never blocks, in its call and in the drop of what it answers: a bounded buffer that refuses
    /// a line it cannot hold whole, or a handoff that takes or refuses the line without a wait and is drained
    /// on another thread; [`serve`] asks a sink that never blocks of `record`. An unwind of the call or of that
    /// drop is caught, and the boundary that catches it drops the unwind's payload on the owner's thread
    /// before it returns: the payload's drop owes the same. A descriptor of the process, its standard output
    /// among them, is no such writer on its own. In blocking mode a pipe, a terminal or a socket that is
    /// full, as behind a reader that stalls, holds the write, and with it the first serving turn, the stop
    /// read and the caller's stop, and a stop request whose signal handler restarts the call does not end
    /// that write. In non-blocking mode a full one answers `WouldBlock` and takes nothing, and one with room
    /// for a part of the line can take that part; a pipe takes a line of at most `PIPE_BUF` bytes whole or
    /// answers `WouldBlock`. A
    /// write that starts at or past the process's file size limit is answered with `SIGXFSZ`, and a write to a
    /// pipe whose reader closed with `SIGPIPE`; the default action of each ends the process with its custody
    /// held, outside every unwind boundary. A write to the controlling terminal from a background job, while
    /// the terminal's `TOSTOP` is set, is answered with `SIGTTOU`, or fails as a write where the job's process
    /// group is orphaned. The signal's default action stops the whole process with its custody held until it
    /// is continued: the owner's thread stops with the thread that
    /// wrote, so a handoff drained on another thread keeps no such stop from the owner, and the caller's stop
    /// does not run meanwhile. A caller whose writer reaches a descriptor sets those three signals ignored
    /// for the process, or blocks them on each thread that writes to it, the thread that drains a handoff
    /// among them, ahead of the incarnation: a write that `SIGXFSZ` or `SIGPIPE` would answer then fails as a
    /// write, and one that `SIGTTOU` would answer goes to the terminal. A block stays on its thread for the
    /// thread's life, since the kernel keeps the `SIGXFSZ` or `SIGPIPE` of a refused write pending there and
    /// an unblock would deliver it. `record` and `sink` are written on the owner's thread too, each inside an
    /// unwind boundary: whatever either reaches, the caller passes a writer that never blocks in its call, in
    /// the drop of what it answers or in the drop of such a payload, and owes the signals' dispositions as
    /// well for one that reaches a descriptor. The driver ends no wait of a writer's call or of one of these
    /// drops: one that waits for what the caller's stop would send holds the owner for good.
    pub opens: &'r mut dyn std::io::Write,
    /// The drain bound of each teardown, in microseconds of the turn clock. A drain ends on it only as that
    /// clock's readings advance.
    pub patience_us: u64,
    pub time: &'r time_namespace::Source<'r>,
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

/// The text every open line begins with. A reader that counts an incarnation's opens counts the lines that
/// begin with it and end in their line feed, so a line of another tag on the same writer is no open, and
/// neither is the part of a line that stands at the writer's end without its line feed. A part that a later
/// write joined reads as a line, which is why [`Composition::opens`] takes a writer that takes a line whole or
/// takes nothing.
pub const OPEN: &str = "open ";

pub const UNSTATED: &str =
    "store states no longest request, so its store_deadline_us rests on the deployment's word: ";

/// One open's line without its line feed, in the form [`Composition::opens`] states, with each line feed and
/// carriage return of a cause's text written as a space. The type is private to this module, so the driver
/// alone formats an open's line with it. A caller's own text that begins with [`OPEN`], on the stream behind
/// its writer, would count as a second open, and no type prevents that: ONE-LINE holds for a caller that
/// formats nothing.
#[derive(Debug, Clone, Copy)]
struct OpenLine<'o> {
    volume: VolumeId,
    incarnation: Incarnation,
    state: &'o Path,
    open: &'o Opening,
}

impl fmt::Display for OpenLine<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (volume, incarnation) = (self.volume.as_str(), self.incarnation.get());
        write!(f, "{OPEN}volume={volume} incarnation={incarnation} ")?;
        // An accepted open prints the code `OpenReason` holds for it, so the label has one spelling.
        let (opened, g, a) = match self.open {
            Opening::Warm(g, a) => (OpenReason::OpenedWarm, g, a),
            Opening::Cold(g, a) => (OpenReason::OpenedCold, g, a),
            Opening::Fresh(g, a) => (OpenReason::OpenedFresh, g, a),
            Opening::Refused(cause) => {
                let file = cause.file().map(|name| self.state.join(name));
                let file =
                    file.map_or_else(String::new, |path| format!(" file={}", path.display()));
                let cause = format!("{cause}{file}").replace(['\n', '\r'], " ");
                return write!(f, "refused {cause}");
            }
        };
        write!(f, "{opened} tenure={}.{}", g.get(), a.get())
    }
}

/// Offers `line` with its line feed to `opens` in one `write` call. The writer's answer is dropped here, so its
/// destructor runs inside the caller's unwind boundary: an error, `Interrupted` or a part taken offers the line
/// no second time, as `serve`'s recovery line is offered once, where `write_all` would offer it again for as
/// long as the writer answers `Interrupted`.
fn written(opens: &mut dyn std::io::Write, line: OpenLine<'_>) {
    let mut text = line.to_string();
    text.push('\n');
    let _ = opens.write(text.as_bytes());
    #[cfg(test)]
    if TWICE.get() {
        let _ = opens.write(text.as_bytes());
    }
}

/// One incarnation's end.
#[must_use = "the end carries the stop's result, the unpublished status and the store client"]
pub struct Ending<S, L, Z, T> {
    /// The incarnation's one exit (ONE-EXIT).
    pub exit: Exit,
    /// The role [`begin`] read for the host. `None` for an end ahead of that read ([`Unbegun::role`]).
    pub role: Option<Role>,
    /// How the park behind an exit that parks ended: [`Rerun::RoleChanged`], [`Rerun::Records`], [`Exit::Stopped`],
    /// or [`Rerun::Unwound`] where a role read of the park unwound. `None` where the incarnation did not park:
    /// its exit does not park, its stop was not proven, or its exit parks and the lane's end lost the store
    /// client ([`Ending::client`] reads `None`), so no role could be read. That last end publishes no parked
    /// status, and its caller reruns the process as it does behind a park that ended [`Rerun::Records`].
    pub left: Option<Exit>,
    pub open: Opening,
    /// The counters of a tenure's volume and of its PUTs, read by its owner's shutdown, behind the last publication and
    /// the last RESULT. `None` where no owner served and where one did not shut down.
    pub counted: Option<(VolumeReport, crate::net::PutReport)>,
    /// The checkpoint passes that ended last, and behind them the one that the tenure's end cut off, as the tenure's
    /// last turn read them.
    pub passes: Vec<PassEnd>,
    /// The class of the sequence's own refusal, as the volume's recovery status took it ([`Ended::refusal`]);
    /// `None` for an end no sequence's refusal made.
    pub refusal: Option<RecoveryRefusal>,
    /// The outcome of the cold fallback, for a bring-up that ended short of `Live`.
    pub fallback: Option<Fell>,
    /// The final status whose hand-over failed on every try, for the supervisor's hand-over before the volume's
    /// next incarnation starts. Behind a park that publishes it is the parked status, which is built on the final
    /// status and stands for it: `None` once the cell took that status, and the parked status itself where the
    /// cell took it at no publication. A park behind duties with no status link and a park behind another
    /// shard's name (a retired role's from
    /// its start, another end's from the judged role read of its park, where that read returned the name) has no
    /// final status to build on: its parked status is built
    /// on the `Starting` status, with the exit's label and no entry, and is handed back the same way. The park of
    /// a shared-reach restart that refused a shard record that no host can complete on has none either: its parked
    /// status carries the entry of that refusal ([`Unbegun::unrepaired`]) and is handed back the same way. The
    /// retirement park of a fresh acquisition or of a short bring-up publishes the status built for its request
    /// (REQUEST-PARK), which is handed back the same way.
    /// When a park clears its parked status on a `Rerun::RoleChanged` exit, it returns `None` for the parked status and preserves `unpublished`.
    pub unpublished: Option<Box<Status>>,
    /// What became of the custody the incarnation left.
    pub stopped: Stopped<Z, T>,
    /// The store client, where it survived: a lane's start that took the client and then failed or unwound, a
    /// start that lost the lane it had begun among them, and a lane whose end unwound, drop it. An exit that
    /// parks runs no park where the client is lost, and `left` is `None` then.
    pub client: Option<Client<S, L>>,
    /// The request to retire of a restart whose caller's intake refused it or unwound (RETIRE-HANDED). `None`
    /// where the intake took the request and where the incarnation handed none over.
    pub unreceived: Option<Box<Retiring>>,
}

/// A restart's request to retire, as its incarnation hands it to its caller's intake (RETIRE-HANDED): what the
/// restart observed and what its refusal asks, for a caller that keeps the request where an operator reads it.
/// It is no status: it names no tenure, no phase and no flip flag, and the host's agent reads nothing of it.
///
/// A holder reads it against the volume's runs and the shard record. Any later run of the volume supersedes it,
/// whether or not that run hands a request over, so it stands only while `run` is the volume's latest run; an
/// incarnation number orders a volume's runs within one host boot alone. The request is current while the shard
/// record holds `target` with `volume` active: a restart's request names its exact tenure and takes no later
/// attempt. `observed` is the `(g, owner, E)` of the record the role read returned, and `target` is the exit's.
/// `observed` decides no currency and is no value derived from `target`: for example, `(observed.E, target.E)`
/// reads `(4, 6)` where a write moved the record between the role read and the sequence's read and the restart
/// then bumped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retiring {
    pub host: Host,
    pub volume: VolumeId,
    pub shard: Shard,
    /// The process id and incarnation of the run that refused ([`Announce::run`]).
    pub run: Run,
    /// The `(g, owner, E)` the request names: the target of the run's [`Exit::Retire`].
    pub target: Target,
    /// The `(g, owner, E)` of the shard record the run's role read returned.
    pub observed: Target,
    /// The refusal's check, as the volume's recovery status took it.
    pub check: Option<RecoveryCheck>,
    /// The class of the store error behind the refusal, for a check that has one.
    pub store: Option<StoreClass>,
    /// The refusal's next step, which reads `flip` for a request.
    pub next: Option<RecoveryNext>,
    /// The label of the run's exit, `retire`.
    pub ended: Label,
}

/// What became of the custody an incarnation left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped<Z, T> {
    /// The caller's stop took the custody and returned this.
    Custody(Result<(), Z>),
    /// The incarnation's connect never ran, or its call unwound and returned nothing, so it took no custody of
    /// a disk, and its exit does not park: no stop ran and its transport returns. An end whose connect ran
    /// and returned an attach error reads
    /// [`Stopped::Custody`] on every exit, since its stop was handed [`Held::Refused`].
    Nothing(T),
}

/// Runs one incarnation to its one exit: [`begin`], which for a standby or unnamed role is the wait and the takeover of
/// [`standby`]; for a tenure, [`bring_up`], and [`settle`] where the bring-up
/// ends short of `Live`; for a `Live` owner, the store lane's start through `lane`, the duties, [`serve`] and the
/// lane's end; and for an exit that parks, the wait, with no second recovery, behind the parked status where the
/// park publishes one (ONE-EXIT states which parks do).
///
/// `now_us` is the owner's turn clock, the timeline of every phase: a standby's wait reads its own clock
/// ([`Composition::witness_us`]), which reads that timeline too. `vet` is the caller's vetting step, which
/// [`begin`] calls as it states: once, for a restart or fresh role, with the store client and the records of the
/// role read, ahead of every write of the sequence. A step that [`begin`] did not call, and the step of an
/// incarnation whose periods were refused ahead of [`begin`], is dropped uncalled inside an unwind boundary.
/// A standby retains the vetting step until the driver drops it.
/// If the drop unwinds, [`Rerun::Unwound`] overrides the exit selected by the incarnation's phases:
/// the refused open keeps its cause and `opened`
/// is told of it once, and no park runs, since that exit does not park. The serving clock
/// ([`Composition::clock`]) that no authority took is dropped the same way by the phase that holds it at that
/// end: ahead of [`begin`] for refused periods, in [`begin`] ahead of its sequence, and in [`recover`] and
/// [`stand_by`] behind theirs. So is the connect of [`Composition::device`] that no fencer called, by the same
/// phases at the same ends, behind the clock and inside a boundary of its own. LENT-DROPS in [`super`] lists
/// these drops with their paths; every other value the caller lends drops outside those boundaries, and
/// without unwinding. An end that holds no custody runs no
/// stop, and the transport and the client return. A standby's end whose fencer released a driver or a table,
/// or whose takeover's connect returned an attach error,
/// hands that custody to the caller's stop, and so does a standby's tenure, which such a drop ends ahead of
/// its bring-up as a refused open whose cause is that exit, with its driver for the stop. `lane` starts the store lane over the
/// client, which it takes from the place it is given, so a thread scope stays with the caller; a start that
/// fails ends the tenure with [`Exit::Fault`] before it serves, with the kind of its error alone, as duties that
/// refuse their capture policy do,
/// whose started lane ends behind the caller's stop and returns its client; and a start, a reading of the turn
/// clock behind it or a build of the duties that unwinds ends it [`Rerun::Unwound`], as a start does whose
/// error unwinds as it drops. The start runs on the owner's thread with the owner `Live`, and its error drops
/// there, as the payload of an unwind of either does, ahead of the owner's teardown: a start that blocks, or an
/// error or a payload whose drop does, holds the owner ahead of that teardown and of the caller's stop, and the
/// driver ends no such wait. A start that fails or
/// unwinds with the client still in its place leaves it there, and the client returns in the result, behind the
/// caller's stop. Each of these ends goes through the owner's teardown and the caller's stop. A teardown's last
/// shutdown, behind these ends and behind the serving loop, runs inside an unwind boundary as [`settle`]'s
/// release does: where it unwinds the incarnation ends [`Rerun::Unwound`] and the stop takes
/// [`Held::Unwound`]. A lane that `lane` handed back and whose duties were not built ends
/// behind the caller's stop too and returns its client: the lane behind a reading that unwound, a lane that
/// came from its start with a job outstanding, which ends the tenure with the fault [`OUTSTANDING`], and the
/// lane a builder of the duties that unwound left, on its own or inside the duties as far as they stand. The
/// driver orders the lane that `lane` hands back in `Ok`, and no other: `lane` returns its lane straight behind
/// the start, with no fallible work and no job submitted behind it. A lane that the closure started and then
/// lost, by an error or an unwind of its own, ends inside the closure, ahead of the stop, and a threaded lane
/// with a job at work is joined there.
/// `intake` takes the request to retire of a restart's own sequence, where the incarnation ends on one
/// (RETIRE-HANDED): it is called
/// at most once, on the owner's thread, behind the caller's stop and ahead of the park, whatever the stop
/// answered, and answers whether it took the request. It runs inside an unwind boundary, and a request it
/// refuses or unwinds on comes back in [`Ending::unreceived`]. A caller with no place that keeps such a request
/// passes an intake that refuses. Its work is bounded and never blocks, as `opened` holds its report: the
/// driver ends no wait of it, and the park begins behind its return.
/// `opened` takes the open's outcome exactly once for each open, at the point the open ends: an accepted open
/// behind the duties' build and ahead of the first serving turn, and a refused one ahead of the caller's stop and
/// of a park. Directly ahead of that call the driver offers the open's line to [`Composition::opens`]
/// (ONE-LINE): a caller that prints an open passes a writer that keeps that field's duties there, one that
/// never blocks and takes a line whole or not at all, and formats nothing itself; what the writer
/// answers, an unwind among it, keeps no report from its call.
/// A caller that reports an open reports it from that call, since the result returns only once the
/// process stops serving or leaves its park; it runs on the owner's thread, so its work is bounded and never
/// blocks, and a caller whose report can block hands the outcome to a buffer or to another thread. `hook` runs on
/// the owner's thread in each serving turn behind the duties' turn, bounded as [`serve`] states for its duties;
/// between the two the turn's exit is the duties', or else the hook's, behind the exit the owner's state names
/// and ahead of the stop flag, as [`turn`] orders them. A turn the hook ended, by its exit or by the state it
/// left the owner in, publishes its ending status behind the hook ([`Duties::end_turn`]), so a park behind it
/// carries that turn's entry; that holds for a turn the duties ended as well, where the state the hook left
/// names another exit than the one the duties' status was built under, or the hook changed the serving
/// machine's state, its withdrawal cause or its flip request, or what the entry's refusal and withhold are
/// decided from: the window's start, end or last close, the authority's recorded refusal, or an input of the
/// availability withhold (the last refresh, the first or the latest failed read, the peer's read time), which
/// is compared by its inputs since the withhold itself is judged at a clock reading. The status built behind
/// the hook then replaces theirs.
/// Duties with no status link publish none, and a park behind them carries the
/// exit's label and no entry. A serving turn reads the stop request once, behind the hook: a turn that reads it
/// set publishes its ending status too and ends the tenure, [`Exit::Stopped`] where no exit of the owner's
/// state, of the duties or of the hook ends that turn, each of which outranks the request; a status the held
/// cell refused on that turn comes back unpublished where its hand-over fails too, and a request set behind
/// that read ends the tenure one turn later.
/// `stop` is the caller's proven stop of the custody the incarnation leaves (STOP-BEFORE-WAIT): it runs exactly
/// once on each path that took a custody, whose connect ran and refused, or that parks, ahead of the lane's end
/// and of a park, and on no path whose connect never ran, or unwound and returned nothing, and that does not
/// park. A path that parks with its
/// connect never run hands the stop its transport alone ([`Held::Transport`]), and a path whose connect ran and
/// returned an attach error hands it its transport in the custody that says so ([`Held::Refused`]), on an exit
/// that parks and on one that does not; each is a custody like every other.
/// Its `Ok` is the caller's proof for every device of the custody it was handed, the transport beside the disk
/// side, and behind a refused connect any controller the connect closure retained: the driver parks on that
/// word and checks no device itself.
/// Where it returns an error no park follows, the incarnation issues no later device command, and the result
/// carries the error; the custody stays as the closure left it. The stop's error returns behind the lane's end,
/// which waits for the whole job the lane runs, of whichever kind the duties submitted: each store call of it
/// under the periods' store deadline and a listing call under the periods' listing deadline, with no bound on
/// the job as a whole. The driver
/// adds no bound of its own. A stop closure that unwinds takes the custody it was handed with it: the driver
/// cannot return what the closure's frame held. `park` waits until a view period passed, as
/// [`wait`](super::serve::wait) takes it,
/// or until `bound_us` microseconds of it passed, whichever comes first, and returns whether the view period
/// passed. A standby's wait calls it as its view period, with the bound [`stand_by`] states, and reads its role
/// behind each call that answers that the period passed: a `park` that answers so at once paces nothing, and
/// the wait then reads the role back to back until its stop. Behind an exit
/// that parks the driver calls it with a bound of one status period ([`STATUS_US`]) and publishes the parked status
/// ahead of each call, one try a call, which a cell the link side holds refuses until the next. Inside a view
/// period two tries stand one bounded call apart; at a period's end the stop check and the park's role read
/// stand between them as well. So the caller's view period does not age the status past the agent's staleness
/// bound ([`STALE_US`](super::agent::STALE_US)); a `park` that outlasts its bound, a role read as long as the
/// difference, or a cell held across the tries of that long, does. Between two calls the driver reads the stop flag, which ends the
/// park. `opened` runs inside an unwind boundary: a report of a refused open that unwinds is
/// discarded, and a report of an accepted open that unwinds ends the tenure [`Rerun::Unwound`] before it serves,
/// through the owner's teardown, the caller's stop and the lane's end. A panic raised on the owner's thread runs
/// the process's panic hook there, ahead of the boundary that catches its unwind. A payload that
/// `resume_unwind` raises runs no hook: the lane's end resumes a panic of the lane's thread that way, and that
/// panic ran the hook on the lane's thread. So a hook that writes is the process's to bound on every thread that
/// can panic, as its writers are. `stop` and `park` run outside every unwind
/// boundary of the incarnation: an unwind of either leaves through `incarnate`. So does an unwind of
/// [`bring_up`]'s setup ahead of its first turn, where the attach-shape check, the volume's attach and the owner's
/// start call the disk and the transport: the driver and the transport drop in the frame that unwound. And so
/// does an unwind of the caller's code inside a standby's wait, which the arm calls outside its unwind
/// boundary and only while its fencer holds no disk ([`standby`]): `park` as the wait's view period,
/// [`Composition::witness_us`], [`Composition::persist`], a store request of the wait's enrollment and the
/// lookup of a peer's instance that a takeover asks. The driver catches that unwind with its payload kept,
/// drops the uncalled vetting step inside an unwind boundary and resumes the payload, so a step whose drop
/// unwinds leaves the unwind as it is. The client and the transport drop in the frame that
/// unwound, and no disk was connected.
///
/// For refused periods, [`incarnate`] drops [`Composition::clock`], the connect and the [`Single`] admission in that
/// order, each inside its own unwind boundary.
///
/// A role read that names the host standby waits in [`standby`], inside [`begin`]: `park` is the wait's view
/// period, [`Composition::stop`] ends the wait, and [`Composition::witness_us`], [`Composition::window_us`] and
/// [`Composition::persist`] are the rest of its signals. A takeover's tenure goes on as a restart's does,
/// through [`bring_up`], the duties and [`serve`], and its open is warm or cold. A wait that ends ahead of a
/// tenure is a refused open with the cause [`begin`] returned. No exit of the wait parks, so its end follows
/// STOP-BEFORE-WAIT as every end ahead of a tenure does: a driver or a table its fencer released goes to the
/// caller's stop with the transport, an end whose takeover's connect returned an attach error hands the stop
/// the custody that says so, and an end whose connect never ran, or unwound and returned nothing, took no
/// custody and returns its
/// transport with no stop.
///
/// The open is accepted once the owner is `Live` and its duties are built, as [`Opening::accepted`] states.
/// Every other end is a refused open with its [`Cause`]: the one [`begin`] or [`settle`] returned, or else the
/// fault that kept the duties from their build. Serving periods that do not keep POLL-WITHIN-WINDOW under the
/// bounds of `inputs` ([`Periods::within`]) are such a refused open too, ahead of [`begin`]: the incarnation ends
/// with the fault [`UNWINDOWED`], publishes no `Starting` status, issues no store request, connects nothing and
/// starts no lane, and its client and its transport return with no stop. A restart held behind its bump, of
/// unknown reply or refused as unsent, and a fresh acquisition whose refusal reruns
/// hand over as [`begin`] states, a bring-up that ended short hands over as [`settle`] states, and a
/// serving tenure hands over the status its last turn left unpublished; each that fails on every try comes back
/// in [`Ending::unpublished`].
///
/// If the capture side list holds fewer than `min(n_max, slot_bound)` entries
/// ([`CaptureConfig::covers_snapshot`]), `incarnate` refuses the open before [`begin`] with fault
/// `capture SideList` and returns the client and transport as it does for refused periods.
pub fn incarnate<'s, 'a, 'm, 'l, P, D, C, T, S, L, R, K, Z>(
    (gate, standby): (&HostGate, StandbyGate),
    incarnation: Composition<'_, 's, 'a, 'm, 'l, P, C, T, S, L, R, K>,
    mut now_us: impl FnMut() -> u64,
    (vet, lane, opened, intake): (
        impl FnMut(&mut Client<S, L>, Role, &VolumeRecord, &ShardRecord) -> Result<(), String>,
        impl FnOnce(&mut Option<Client<S, L>>) -> std::io::Result<Lane<'l, S, L, P>>,
        impl FnOnce(&Opening),
        impl FnOnce(Retiring) -> bool,
    ),
    mut hook: impl FnMut(&mut Owner<'s, 'a, 'm, P, D, T>, &Duties<'l, S, L, P>, u64) -> Option<Exit>,
    stop: impl FnOnce(Held<'s, 'a, 'm, P, D, T>) -> Result<(), Z>,
    mut park: impl FnMut(u64) -> bool,
) -> Ending<S, L, Z, T>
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
        state,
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
        witness_us,
        window_us,
        persist,
        attached,
        record,
        sink,
        opens,
        patience_us,
        time,
    } = incarnation;
    let (shard, holder) = (inputs.shard(), *inputs.holder());
    let (cell, run, tries) = (&announce.link.status, announce.run, announce.tries.get());
    let unsettled = announce.unsettled;
    // The offer of the open's line and the caller's report are one call that is taken once, the offer first: no
    // path offers a line without the report behind it, or either of them twice. The writer is the caller's: its
    // unwind is dropped as its error is, inside a boundary of its own, so the report still runs.
    let (volume, numbered) = (holder.volume, run.1);
    if client.request_us().is_none() {
        let line = format!(
            "{UNSTATED}volume={} incarnation={} store_deadline_us={}\n",
            volume.as_str(),
            numbered.get(),
            serving.periods.store_deadline_us()
        );
        let _ = contain(|| opens.write(line.as_bytes()).map(drop));
    }
    let mut opened = Some(move |open: &Opening| {
        let line = OpenLine {
            volume,
            incarnation: numbered,
            state,
            open,
        };
        let _ = contain(|| written(&mut *opens, line));
        opened(open);
    });
    // The caller's vetting step has its one owner here. The closure `begin` is given takes the step out for the
    // one call `begin` makes, which consumes it inside `begin`'s unwind boundary; a step `begin` did not call
    // is dropped by `unvetted`.
    let mut vet = Some(vet);
    let starting = Status::idle(shard, holder.volume, run, Phase::Starting);
    let mut refusal = None;
    let mut read = None;
    // Whether the end `begin` returned holds the status of a shared-reach restart's refusal of a record that no
    // host can complete on, whose park wakes on a repaired record. No other end sets it, whatever its exit reads.
    let mut repairable = false;
    // The `(g, owner, E)` of the shard record last passed to the vetting step, which is read only for an ended
    // restart, and the request to retire of a restart whose own sequence ends on one (RETIRE-HANDED).
    let observed = Cell::new(None);
    let mut retiring = None;
    let (mut counted, mut passes) = (None, Vec::new());
    // The client stands here for the lane's start, which takes it once its lane stands: a start that fails or
    // unwinds ahead of that leaves the client here, for the result. A client that a start left here beside the
    // lane it returned drops as the incarnation returns.
    let mut unstarted;
    let unstopped = 'ended: {
        // The serving periods were validated under bounds of the caller's choosing. A tenure serves under the
        // bounds of its inputs, so periods that pass that window start no incarnation: no status is published,
        // no store request is issued and nothing connects; the refused open's line is offered and its caller
        // told at the common end, and the client and the transport return.
        let arena = attachment.storage.has_sequence_arena();
        let indexed = attachment.storage.index_geometry().is_some();
        let bounded = (&inputs.bounds(), client.request_us());
        let side = unserved(&serving, bounded, *budget, (arena, indexed));
        if let Err(fault) = side.clone() {
            // On refusal, `unsequenced` drops `clock`, `device.connect`, and `admit` in that order.
            let admit = device.single.map(|single| single.admit);
            let lent = (clock, device.connect, admit);
            let unconnected = unsequenced::<D, C>(lent, fault.clone(), None);
            break 'ended Unstopped {
                open: Opening::Refused(Cause::Exit(fault)),
                exit: unvetted(&mut vet).unwrap_or(unconnected.exit),
                fallback: None,
                unpublished: None,
                held: Err(endpoint.transport),
                store: Kept::Client(Box::new(client)),
                parks_on: None,
                parks_named: None,
                parking: None,
            };
        }
        let spare = (serving.capture.as_ref()).map_or_else(Cut::new, |(config, headroom, _)| {
            Cut::provided(attachment.storage.most_members(config.n_max), headroom)
        });
        let sources = Sources {
            client: &mut client,
            local,
            plane,
            refusals,
        };
        // `vetting` borrows `vet`, so dropping the closure when `begin` returns leaves any uncalled step in `vet`.
        let vetting =
            |client: &mut Client<S, L>, role: Role, volume: &VolumeRecord, record: &ShardRecord| {
                observed.set(Some(Target::of(record)));
                let step = match role {
                    Role::Standby { .. } | Role::Unnamed => {
                        vet.as_mut().map(|vet| vet(client, role, volume, record))
                    }
                    Role::Restart | Role::Fresh | Role::Retired => {
                        vet.take().map(|mut vet| vet(client, role, volume, record))
                    }
                };
                step.unwrap_or_else(|| Err("the vetting step was taken".to_owned()))
            };
        let selecting = (inputs, instance, execution, vetting);
        let attempts = recovery.recovery(0).attempts;
        let dated = (&mut *recovery, &mut now_us);
        // A standby role's wait is told through the stop flag and the caller's `park`, its view period, which
        // the driver lends here and keeps for a park.
        let waiting = Waiting {
            stop: stopping,
            period: &mut park,
            now: witness_us,
            window_us,
            persist,
            attached,
        };
        // The incarnation attempts `lock_program` before reading the role.
        if let Err(unlocked) = device.arena.platform().lock_program() {
            let (pid, started) = (run.0, run.1.get());
            let (shard, volume) = (shard.get(), holder.volume.as_str());
            let line = format!(
                "line=program-unlocked shard={shard} volume={volume} pid={pid} incarnation={started} {unlocked}\n"
            );
            let _ = contain(|| drop(sink.write(line.as_bytes())));
        }
        let gates = (gate, &standby, time);
        // An unwind of the caller's code inside a standby's wait leaves `begin` (ONE-EXIT) with the vetting step
        // uncalled. The step would then drop in this frame as the unwind passes it, where a drop that unwinds
        // is a second panic and aborts the process. So the unwind is caught with its payload kept, the step is
        // dropped inside the boundary of `unvetted`, and the same payload resumes: the unwind leaves as it is,
        // and nothing reads what the phase borrowed behind it.
        let begun = catch_unwind(AssertUnwindSafe(|| {
            begin(
                gates, &announce, selecting, sources, device, clock, dated, waiting,
            )
        }));
        let begun = match begun {
            Ok(begun) => begun,
            Err(payload) => {
                let _ = unvetted(&mut vet);
                resume_unwind(payload)
            }
        };
        // A standby retains the vetting step until the driver drops it.
        let burst = unvetted(&mut vet);
        let began = recovery.recovery(0).attempts != attempts;
        if let Some(waited_us) = recovery.connect_us().filter(|_| began) {
            let (pid, started) = (run.0, run.1.get());
            let (shard, volume) = (shard.get(), holder.volume.as_str());
            let (seconds, micros) = (waited_us / 1_000_000, waited_us % 1_000_000);
            let line = format!(
                "line=connect-wait shard={shard} volume={volume} pid={pid} incarnation={started} wait_s={seconds}.{micros:06}\n"
            );
            let _ = contain(|| drop(sink.write(line.as_bytes())));
        }
        let (mut tenure, role) = match (begun, burst) {
            (Begun::Tenure { tenure, role }, None) => (tenure, role),
            // Where the step's drop unwound,
            // the tenure is not brought up: the incarnation ends on that unwind's exit as a refused open, and
            // the tenure's driver goes to the caller's stop.
            (Begun::Tenure { tenure, role }, Some(exit)) => {
                read = Some(role);
                let Tenure {
                    authority,
                    fencing,
                    disk,
                    enrolled,
                    named,
                    ..
                } = *tenure;
                let transport = endpoint.transport;
                let held = Held::Driver { disk, transport };
                // The driver stands in the custody for the caller's stop ahead of the drop of what else the
                // tenure held, the authority with its serving clock among it, and that drop runs inside an unwind
                // boundary: the stop follows whatever the drop does.
                let _ = contain(move || drop((authority, fencing, enrolled, named)));
                break 'ended Unstopped::unvetted(exit, Ok(held), client);
            }
            (Begun::Ended(ended), burst) => {
                let Unbegun {
                    exit,
                    cause,
                    refusal: refused,
                    device,
                    role,
                    parking,
                    foreign,
                    unrepaired,
                    unpublished,
                    unheld,
                    requested,
                } = *ended;
                // An end `begin` reached with its vetting step uncalled: where the step's drop unwound, that
                // unwind's exit replaces the end's, and the refused open keeps its cause.
                let exit = burst.unwrap_or(exit);
                refusal = refused;
                read = role;
                repairable = unrepaired.is_some();
                // RETIRE-HANDED: a request to retire that `begin` ends on has one of two forms, never both and never
                // neither: the parked status `requested`, which the park alone offers, or, where `begin` built
                // none, the handover built here for the caller's intake. `begin` builds `requested` for every
                // fresh acquisition's request, so the handover is the request of a restart role whose own
                // sequence refused. What the request reaches turns on the caller's stop: the park runs only
                // behind a proven stop, so behind a stop that is not proven a request with a status is offered
                // by no park and handed to no intake, and the exit alone names its target, while the intake is
                // handed the handover whatever the stop answered.
                // The refusal's check, store class and next step are the recovery part's, whose age is not read.
                if let (Exit::Retire(target), Some(Role::Restart), None) = (&exit, role, &requested)
                {
                    let part = recovery.recovery(0);
                    retiring = observed.get().map(|observed| Retiring {
                        host: holder.host,
                        volume: holder.volume,
                        shard,
                        run,
                        target: *target,
                        observed,
                        check: part.check,
                        store: part.store,
                        next: part.next,
                        ended: Label::from(&exit),
                    });
                }
                let transport = endpoint.transport;
                let held = match device {
                    Release::Driver(disk) => Ok(Held::Driver { disk, transport }),
                    Release::Outstanding(table) => Ok(Held::Table { table, transport }),
                    // A connect that ran and refused may have kept a controller, which the stop alone can
                    // settle or prove: the end hands the stop the custody that says so, on every exit.
                    Release::Refused => Ok(Held::Refused(transport)),
                    Release::Unconnected => Err(transport),
                };
                // REQUEST-PARK: a fresh acquisition's request to retire, a resumed one's under a restart role among
                // them, parks on the status `begin` built for it.
                let parks_named = (requested.is_none() && unheld.is_none()).then_some(starting);
                let parks_on = unheld.or(requested).or(foreign.then_some(starting));
                // A shared-reach restart refused on a record that no host can complete on parks on the status of
                // that refusal and, as the park for want of a holder does, judges no role read for another shard's
                // name. That status and `unheld` never both hold: each is the status of its own refused check.
                let (parks_on, parks_named) = match unrepaired {
                    Some(status) => (Some(status), None),
                    None => (parks_on, parks_named),
                };
                break 'ended Unstopped {
                    exit,
                    open: Opening::Refused(cause),
                    fallback: None,
                    unpublished,
                    held,
                    store: Kept::Client(Box::new(client)),
                    parks_on,
                    parks_named,
                    parking,
                };
            }
        };
        read = Some(role);
        let accepted = Opening::accepted(&tenure, role);
        let until = progress_until(recovery.started_us());
        tenure.capturing(until.filter(|_| serving.capture.is_some()));
        // The checkpoint the tenure's load is given, for the fallback of a bring-up that ends short: the warm
        // source's own value, read ahead of the bring-up that consumes the tenure, and no reading of the
        // tenure's read, which the fallback's drop conditions on.
        let given = tenure.warm().map(WarmSource::named);
        let handover = Handover {
            holder,
            shard,
            run,
            ended: handed_label(role, announce.ended),
            status: cell,
            recovery: *recovery,
            tries,
            sink: &mut *sink,
        };
        // A stop request during the bring-up withdraws the attachment's storage once, which is how [`bring_up`]
        // is stopped; every other phase reads the bare clock. The flag is read behind the caller's clock, so a
        // request set inside a reading, the bring-up's last one included, is seen by that reading's turn.
        let (storage, mut withdrawn) = (attachment.storage, false);
        let rising = || {
            let at = now_us();
            if !withdrawn && stopping.load(Ordering::Acquire) && storage.is_issued() {
                storage.withdraw();
                withdrawn = true;
            }
            at
        };
        let mut stated = budget.stating(side.unwrap_or(0));
        let brought = {
            // `enrolled` is `Some` for a single-reach tenure, whose bring-up reads the shard record to open its window
            // and writes the label through `client`.
            let mut renewal = (tenure.enrolled.is_some()).then(|| Renewal::new(&mut client));
            bring_up(
                (gate, time),
                *tenure,
                attachment,
                endpoint,
                &mut stated,
                renewal.as_mut(),
                rising,
                handover,
            )
        };
        *budget = stated.stating(0);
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
                    given,
                    recovery,
                    (cell, announce.tries),
                    bounded,
                );
                // A bring-up short of `Live` served no tenure: its park publishes, for a request to retire, the
                // status the bring-up built for it (REQUEST-PARK).
                // A park at the bound of held warm ends is given neither status below and publishes nothing, so
                // the agent keeps the last status the cell took (FALLBACK-PAIRED).
                let refused = device_status((&holder, shard, run), &settled.exit);
                break 'ended Unstopped {
                    exit: settled.exit,
                    open: Opening::Refused(settled.cause),
                    fallback: Some(settled.fallback),
                    unpublished: settled.unpublished,
                    held: Ok(settled.held),
                    store: Kept::Client(Box::new(client)),
                    parks_on: refused.or(settled.requested),
                    parks_named: None,
                    parking: Some(Parking::Restart),
                };
            }
        };
        let records = Records { holder, instance };
        let linking = (announce.link, run, *recovery, announce.ended);
        // The lane's start, the reading the duties are built at and the duties' build each have an unwind
        // boundary of their own, and each ends the tenure through the owner's teardown. A started lane stands
        // outside the reading's boundary and outside the build's: where the reading unwinds, or the lane came
        // with a job outstanding, the lane is kept; and the builders work on the lane and on the duties in
        // two places of this frame, so duties that refused their capture policy and a builder that unwound
        // leave the lane in one of them, on its own or inside the duties as far as they stand. Every lane that
        // `lane` hands back therefore ends behind the caller's stop.
        let unwound = Exit::Rerun(Rerun::Unwound);
        unstarted = Some(client);
        // The caller's error leaves the boundary as its kind alone, so the error drops inside it: a payload
        // whose drop unwinds ends the tenure as a start that unwound does.
        let started = contain(|| lane(&mut unstarted).map_err(|error| error.kind()));
        let mut left = || {
            unstarted
                .take()
                .map_or(Kept::Lost, |client| Kept::Client(Box::new(client)))
        };
        let built = match started {
            Err(_) => Err((unwound, left())),
            Ok(Err(kind)) => Err((Exit::Fault(format!("lane {kind:?}")), left())),
            Ok(Ok(lane)) => match contain(&mut now_us) {
                Err(_) => Err((unwound, Kept::Lane(Box::new(lane)))),
                Ok(_) if !lane.is_idle() => {
                    let fault = Exit::Fault(OUTSTANDING.to_owned());
                    Err((fault, Kept::Lane(Box::new(lane))))
                }
                Ok(at) => {
                    let charged = (&mut *budget, spare, at);
                    let gates = (gate, standby);
                    let (mut started, mut duties) = (Some(lane), None);
                    let building = (&mut started, &mut duties);
                    let built =
                        contain(|| dutied(gates, building, records, serving, linking, charged));
                    match (built, duties, started) {
                        (Ok(Ok(())), Some(duties), _) => Ok(duties),
                        (built, duties, started) => {
                            let fault = built.ok().and_then(Result::err).unwrap_or(unwound);
                            let kept = match (duties, started) {
                                (Some(duties), _) => Kept::Duties(Box::new(duties)),
                                (None, Some(lane)) => Kept::Lane(Box::new(lane)),
                                (None, None) => Kept::Lost,
                            };
                            Err((fault, kept))
                        }
                    }
                }
            },
        };
        let mut duties = match built {
            Ok(duties) => duties,
            Err((fault, store)) => {
                let torn = torn_down(gate, owner, &mut now_us, patience_us);
                break 'ended Unstopped {
                    open: Opening::Refused(Cause::Exit(fault.clone())),
                    exit: fault,
                    fallback: None,
                    unpublished: None,
                    held: Ok(Held::torn(torn)),
                    store,
                    parks_on: None,
                    parks_named: None,
                    parking: Some(Parking::Restart),
                };
            }
        };
        // The caller's report runs inside an unwind boundary. A report that unwinds serves nothing: the owner's
        // teardown, the caller's stop and the lane's end still follow.
        let told = opened
            .take()
            .map_or(Ok(()), |opened| contain(|| opened(&accepted)));
        if told.is_err() {
            let torn = torn_down(gate, owner, &mut now_us, patience_us);
            break 'ended Unstopped {
                exit: Exit::Rerun(Rerun::Unwound),
                open: accepted,
                fallback: None,
                unpublished: None,
                held: Ok(Held::torn(torn)),
                store: Kept::Duties(Box::new(duties)),
                parks_on: None,
                parks_named: None,
                parking: Some(Parking::Restart),
            };
        }
        // The serving loop reads the stop request as each turn read it behind its hook, so the turn that ends
        // the tenure on the request is the turn that published its ending status. A request set behind that
        // read ends the tenure one turn later.
        let stops = AtomicBool::new(false);
        // What a status reports of the serving machine beside its ages: the state, the withdrawal cause and the
        // flip request; and what its entry's refusal and withhold are decided from at the status's clock reading:
        // the window's start, end and last close, the authority's recorded refusal, and the withhold's inputs
        // (the last refresh, the first and the latest failed read and the peer's read time), which stand here for
        // the withhold, since that is judged against the reading. No reading here takes a clock sample.
        let standing = |owner: &Owner<'s, 'a, 'm, P, D, T>| {
            (
                owner.authority_state(),
                owner.authority_withdrawal(),
                owner.authority_flip(),
                owner.serving_window(),
                owner.authority_refusal(),
                owner.withhold(),
            )
        };
        // The serving loop's sample and the duties' readings behind it are readings of the one turn clock. Each
        // borrows the clock for its one call, and neither reads inside the other.
        let clock = std::cell::RefCell::new(&mut now_us);
        let turns = |owner: &mut Owner<'s, 'a, 'm, P, D, T>, now| {
            let duty = duties.turn_reading(owner, now, &mut || (*clock.borrow_mut())());
            #[cfg(test)]
            if duty.is_some() {
                at(Point::DutyEnds);
            }
            // Where the duties built this turn's ending status, the exit the owner's state named as their turn
            // left it, and what `standing` reads of the serving machine, none of which reads a clock: the hook's
            // work is judged against them. They are read behind the duties' turn and not at
            // their build; no poll of the owner stands between the two, and the owner's state moves in a poll.
            // A turn that ends no tenure reads nothing here.
            let built = duties.ending_status().is_some();
            let before = if built { ended(owner) } else { None };
            let stood = built.then(|| standing(owner));
            let hooked = hook(owner, &duties, now);
            // The turn's ending status is built behind the hook, from the owner as the hook left it: on a turn
            // the hook ended by its exit, on a turn that reads the stop request set, and on a turn the state the
            // hook left names an exit. A status the duties built ahead of the hook stands, their exit ahead of
            // the hook's, unless that state names another exit than the one their status was built under, which
            // outranks theirs, or the hook changed what `standing` reads: the serving machine's state, its
            // withdrawal cause or its flip request, which the status's phase and entry report, or the window, the
            // recorded refusal or an input of the withhold, from which the entry's refusal and withhold are
            // decided. The status of the state the hook left then replaces the earlier one. The serving loop
            // reads the owner's state once more behind the record's write; an exit that only that read shows
            // ends the turn on the ending status as it stands here, which is none where this turn built none.
            let stop = stopping.load(Ordering::Acquire);
            let after = ended(owner);
            let ends = match built {
                true => (after.is_some() && after != before) || stood != Some(standing(owner)),
                false => stop || hooked.is_some() || after.is_some(),
            };
            if ends {
                duties.end_turn(owner, now);
            }
            if built || ends {
                passes = duties.last_passes(owner, now);
            }
            stops.store(stop, Ordering::Release);
            duty.or(hooked)
        };
        // The serving loop ends in the owner's teardown, whose last shutdown makes the one driver call it leaves
        // unguarded: an unwind there drops the owner in its frame, and the tenure ends through its one exit with
        // nothing of the disk side left to hand over.
        let sample = || (*clock.borrow_mut())();
        let served = contain(|| serve(gate, owner, &stops, sample, turns, record, patience_us));
        let (exit, held) = match served {
            Ok(Served::Ended { exit, shutdown }) => {
                counted = Some((shutdown.volume, shutdown.puts));
                (exit, Held::shut(*shutdown))
            }
            Ok(Served::Kept { ending, kept }) => (ending, Held::Owner(kept)),
            Err(_) => (Exit::Rerun(Rerun::Unwound), Held::Unwound(None)),
        };
        let unpublished = duties.take_unpublished();
        Unstopped {
            exit,
            open: accepted,
            fallback: None,
            unpublished: unpublished.and_then(|last| hand_over(cell, last, tries).err()),
            held: Ok(held),
            parks_on: Some(duties.ending_status().unwrap_or(starting)),
            parks_named: None,
            parking: Some(Parking::Restart),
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
        parks_on,
        parks_named,
        parking,
    } = unstopped;
    // A custody whose release unwound ends the incarnation unwound, whatever exit its phases named.
    let exit = match &held {
        Ok(held) => held.ending(exit),
        Err(_) => exit,
    };
    if let Some(opened) = opened {
        // A report of a refused open that unwinds is discarded: the caller's stop still follows.
        let _ = contain(|| opened(&open));
    }
    let stopped = match held {
        Ok(held) => Stopped::Custody(stop(held)),
        // An end whose connect never ran, or unwound and returned nothing, took no custody of a disk. Where it
        // parks, which an unwound connect's end never does, it hands its transport alone to the caller's stop,
        // ahead of the park's status, wait and role reads; where that stop errs, no park follows.
        Err(transport) if exit.parks() => Stopped::Custody(stop(Held::Transport(transport))),
        Err(transport) => Stopped::Nothing(transport),
    };
    let mut client = match store {
        Kept::Client(client) => Some(*client),
        Kept::Duties(duties) => {
            #[cfg(test)]
            at(Point::LaneEnds);
            // The lane's end resumes a panic of its thread, behind which the client is lost.
            contain(|| duties.end()).ok()
        }
        Kept::Lane(lane) => {
            #[cfg(test)]
            at(Point::LaneEnds);
            contain(|| lane.end()).ok()
        }
        Kept::Lost => None,
    };
    let proven = !matches!(stopped, Stopped::Custody(Err(_)));
    // RETIRE-HANDED: the caller's intake is handed the request of a restart's own sequence once, behind the stop
    // and ahead
    // of the park, inside an unwind boundary. Its answer is the receipt: a request it refused, or unwound on,
    // comes back in the result, and no answer starts or bars the park.
    let unreceived = retiring.and_then(|retiring| {
        let taken = contain(|| intake(retiring));
        (!matches!(taken, Ok(true))).then(|| Box::new(retiring))
    });
    let mut unpublished = unpublished;
    let left = match (client.as_mut(), parking) {
        (Some(client), Some(role)) if exit.parks() && proven => {
            // The park at the bound of held warm ends publishes nothing: its line says that the stop is proven
            // and the park begins, and whether the bring-up's turn unwound (`Composition::sink`).
            let warm = matches!(exit, Exit::Refused(Refusal::WarmLoad(_)));
            let unwound = Opening::Refused(Cause::Exit(Exit::Rerun(Rerun::Unwound)));
            let unproven = warm && open == unwound;
            if warm {
                let (pid, started) = (run.0, run.1.get());
                let (shard, volume) = (shard.get(), holder.volume.as_str());
                let cycle = if unproven { " cycle=unproven" } else { "" };
                let line = format!(
                    "line=held-warm-park shard={shard} volume={volume} pid={pid} incarnation={started}{cycle}\n"
                );
                let _ = contain(|| drop(sink.write(line.as_bytes())));
            }
            let status = parks_on.map(|status| status.parked(&exit));
            let named = parks_named.map(|status| status.parked(&exit));
            let publishing = (inputs, cell, status, named);
            let waiting = (role, repairable);
            // UNPROVEN-PARK-READS-NOTHING: behind a turn that unwound a store call can stand that no tally
            // counted, so that park issues no request on the client, a role read among them: it waits for the
            // stop request alone.
            let (left, published) = match unproven {
                true => (unread(stopping, &mut park), None),
                false => parked(gate, publishing, waiting, client, stopping, park),
            };
            let left = match left {
                Exit::Rerun(Rerun::RoleChanged) => Exit::Rerun(Settling::new(unsettled).changed()),
                left => left,
            };
            // A parked status is built on the final status and stands for it: none is left unpublished once
            // the cell took it, and where the cell took it at no publication it is the status to hand over. A
            // park that publishes nothing is no hand-over, and leaves an unpublished status as it is.
            if let Some((status, taken)) = published {
                unpublished = (!taken).then(|| Box::new(status));
            }
            Some(left)
        }
        _ => None,
    };
    Ending {
        exit,
        role: read,
        left,
        open,
        counted,
        passes,
        refusal,
        fallback,
        unpublished,
        stopped,
        client,
        unreceived,
    }
}

/// Drops a vetting step that [`begin`] did not call, inside an unwind boundary, and returns the exit of an
/// incarnation whose step unwound in that drop: [`Rerun::Unwound`]. `None` for a drop that returned and for a
/// step [`begin`] called, which that call consumed.
fn unvetted<V>(vet: &mut Option<V>) -> Option<Exit> {
    contain(|| drop(vet.take()))
        .is_err()
        .then_some(Exit::Rerun(Rerun::Unwound))
}

/// Where the store client stands when an incarnation's work ends.
enum Kept<'l, S, L, P: Platform> {
    Client(Box<Client<S, L>>),
    /// The tenure's duties hold the lane, whose end returns the client.
    Duties(Box<Duties<'l, S, L, P>>),
    /// A started lane no duties were built over, whose end returns the client.
    Lane(Box<Lane<'l, S, L, P>>),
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
    parks_on: Option<Status>,
    /// The status a park behind this end that began with none takes as its parked status at the one role read
    /// it judges, its first, where that read returns another shard's name on the
    /// volume this host still owns as active ([`parked`]).
    /// When both `parks_on` and `parks_named` hold `Some(starting)`, the park began with `starting` for another shard's name.
    parks_named: Option<Status>,
    /// The role a park behind this end waits in. `None` for an end ahead of [`begin`] and for an end of [`begin`]
    /// that carries none ([`Unbegun::parking`]), whose exits do not park.
    parking: Option<Parking>,
}

impl<'s, 'a, 'm, 'l, P: Platform, D: Disk, T, S, L> Unstopped<'s, 'a, 'm, 'l, P, D, T, S, L> {
    /// The end of an incarnation that refused no open and whose uncalled vetting step unwound as it dropped:
    /// a refused open whose cause is `exit`, that unwind's exit, with `held` for the caller's stop, the store
    /// client kept and no park.
    fn unvetted(
        exit: Exit,
        held: Result<Held<'s, 'a, 'm, P, D, T>, T>,
        client: Client<S, L>,
    ) -> Self {
        Self {
            open: Opening::Refused(Cause::Exit(exit.clone())),
            exit,
            fallback: None,
            unpublished: None,
            held,
            store: Kept::Client(Box::new(client)),
            parks_on: None,
            parks_named: None,
            parking: None,
        }
    }
}

/// The park of a warm bring-up whose turn unwound, at the bound of held warm ends (UNPROVEN-PARK-READS-NOTHING):
/// it reads `stop` ahead of each call of `park`, calls `park` with one status period and ends [`Exit::Stopped`]
/// at the first `stop` it reads. It reads no role and issues no store request, so no changed role ends it: it
/// ends with its process.
fn unread(stop: &AtomicBool, mut park: impl FnMut(u64) -> bool) -> Exit {
    while !stop.load(Ordering::Acquire) {
        let _ = park(STATUS_US);
    }
    Exit::Stopped
}

/// Holds a process whose incarnation ended through an exit that parks: publishes `status`, its parked status
/// where the park has one (ONE-EXIT states which parks do; with `None` it publishes nothing as it begins, and
/// the paragraph on `named` says what it may take later),
/// to `cell` as the park begins and again ahead of each call of `park`, since
/// the agent reads it for no longer than its staleness bound; and waits in
/// [`wait_seen`] in `role`, the role the incarnation's outcome implies. A view period of the wait is waited out in
/// calls of `park` bounded by one status period, as [`incarnate`] states for its `park`, and a `stop` that is
/// set between two calls ends the period. The park's first role read comes ahead of its first
/// period. From the first read onward, a read of `role` or a retired role keeps the park unless
/// the park holds `named` as its status and the read's volume record names this shard or none, and every
/// other role ends it [`Rerun::RoleChanged`], so a role that changed before the park began ends it with no
/// period passed. A `stop` that is set as the park begins ends it ahead of its first role read. The park issues
/// role reads alone. A role read that fails on a withdrawn client ends it [`Rerun::Records`], one that fails on
/// a usable client is read again a period later, and a role read that unwinds, the first or a later one, ends
/// it [`Rerun::Unwound`].
/// If the park stored `named` on its first read or started with both `status` and `named`, it clears the parked status and ends with [`Rerun::RoleChanged`] on the first subsequent successful role read for which
/// `volume_state(record, volume) != Err(VolumeMismatch::ForeignShard)`, regardless of the returned role.
///
/// A park that begins with no parked status judges one of its role reads for another shard's name on the volume
/// this host still owns as active ([`named_elsewhere`]), where its caller gave it `named`: its first, whether
/// that read returns the two records or fails on a usable client. Where that read returns such a pair the park
/// takes `named` as its parked status and
/// publishes it ahead of each call of `park` from then on; the first such call follows that read with no store
/// request between
/// (ONE-EXIT). Where that read returns any other pair, or fails, the park takes no status, at that read or at a
/// later one: a name that lands behind the judged read publishes nothing, and the agent's silence rule reads the
/// process silent past the restart grace.
/// A first read that fails on a usable client closes the judgment too: the park reads its
/// role again a period later, and that read is not judged, since a judgment that stayed open while reads fail
/// would stretch the one read's window to the length of a store outage. The judged read is one of the park's
/// own role reads, which stand
/// behind the caller's stop (STOP-BEFORE-WAIT) and run inside an unwind boundary. A park that reads no role,
/// one that begins with the `stop` set among them, takes none.
///
/// A park behind a shared-reach restart's refusal of a shard record that no host can complete on (`repairable`,
/// ONE-EXIT) begins with `status`, the status of that refusal, and with no `named`: it judges no role read for
/// another shard's name and keeps its status where such a name comes and goes. It ends [`Rerun::RoleChanged`] at
/// its first role read, the park's first among them, that returns `role` over a shard record that passes the
/// checks of [`restart::completable`], the writer's LSN bound and the two grounds of the refusal, and clears its
/// parked status at that end, as the end on a name that left
/// does. A pair that carries another shard's name reads as a retired role (`recover::classify`), which keeps the
/// park, so the park ends on no read of such a pair.
///
/// The result identifies how the park ended, its final parked status, and whether the cell took that status at
/// any publication. If the cell refused every publication of the final status, the park returns
/// `Some((status, false))` for the supervisor's hand-over. The park returns `None` for the status where it never
/// had one, or where it cleared `named` on the role read that ended the park.
fn parked<S: Store, L: WatermarkLog>(
    gate: &HostGate,
    (inputs, cell, status, mut named): (&Inputs, &StatusCell, Option<Status>, Option<Status>),
    (role, repairable): (Parking, bool),
    client: &mut Client<S, L>,
    stop: &AtomicBool,
    mut park: impl FnMut(u64) -> bool,
) -> (Exit, Option<(Status, bool)>) {
    let (shard, holder) = (inputs.shard(), inputs.holder());
    // The parked status is published as the park begins and again ahead of each call of `park`, taken or not.
    // The agent seals a report's entries from statuses newer than its staleness bound alone, so a status
    // published once a view period would age out of the host's reports, with its flip request, under a view
    // period longer than that bound. A park with no parked status publishes nothing until it takes one (`seen`).
    let status = Cell::new(status);
    let publish = || status.get().is_some_and(|status| cell.publish(status));
    let taken = Cell::new(publish());
    // `wait` calls its period ahead of each role read. The first call passes none, so the park's first read
    // follows its stop flag at once and is judged by the rule of every later read.
    let mut began = false;
    let period = || {
        while std::mem::replace(&mut began, true) {
            taken.set(publish() || taken.get());
            if park(STATUS_US) || stop.load(Ordering::Acquire) {
                break;
            }
        }
    };
    // HOLD-UNDER-NAMED-SHARD: a park with no parked status judges one role read for another shard's name on the
    // volume this host still owns as active, its first, and takes `named` where
    // that read returns one. The period publishes it ahead of the next call of `park`, which follows the read
    // at once: a read of such a pair returns the retired role, which keeps the park. The first read spends
    // `named` whatever it holds, a failure on a usable client included, so no later read takes a status.
    // `took` records an initial `status` paired with `named`, or a `named` status accepted by `named_elsewhere` on the first read.
    // Once `took` is set, the first successful read whose `volume_state` differs from `Err(VolumeMismatch::ForeignShard)` ends the park.
    let mut took = status.get().is_some() && named.take().is_some();
    let seen = |read: &Surveyed| {
        // The wake of a park on a record that no host can complete on: a read of the park's role over a record
        // that passes the checks of `restart::completable` ends the park, which hands back no parked status,
        // as the end on a name that left does below.
        let repaired = repairable
            && matches!(read, Ok((read, volume, record))
                if *read == Role::from(role) && restart::completable(record, &volume.layout).is_ok());
        if repaired {
            if taken.get() {
                let _ = cell.take();
            }
            status.set(None);
            return true;
        }
        if let Some(named) = named.take() {
            if let Ok((_, volume, record)) = read
                && named_elsewhere(holder, record, volume)
            {
                status.set(Some(named));
                took = true;
            }
            return false;
        }
        let ends = took
            && matches!(read, Ok((_, volume, record))
                if volume_state(record, volume) != Err(VolumeMismatch::ForeignShard));
        if ends {
            // `taken` means `cell` accepted this park's status, so any status still waiting belongs to the ending park.
            if taken.get() {
                let _ = cell.take();
            }
            // Clearing `status` on this `RoleChanged` exit makes the park return `None` for its parked status.
            status.set(None);
        }
        ends
    };
    let left = wait_seen(
        gate,
        role.into(),
        (shard, holder),
        client,
        stop,
        period,
        seen,
    );
    (left, status.get().map(|status| (status, taken.get())))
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
    /// The duties' turn of a serving turn returned an exit, ahead of the caller's hook on that turn.
    DutyEnds,
}

/// The hook a test build plants for the points inside an incarnation.
#[cfg(test)]
pub(crate) type Planted = Box<dyn FnMut(Point)>;

#[cfg(test)]
thread_local! {
    pub(crate) static AT: std::cell::RefCell<Option<Planted>> = const { std::cell::RefCell::new(None) };
    /// A test build's plant: while set, an open's line is written a second time.
    pub(crate) static TWICE: Cell<bool> = const { Cell::new(false) };
    /// A test build's plant: while set, [`standby`] starts its fencer's device ahead of the arm, so the wait is
    /// handed a fencer that connected.
    pub(crate) static EARLY: Cell<bool> = const { Cell::new(false) };
    pub(crate) static SILENT: Cell<bool> = const { Cell::new(false) };
}

/// Holds the plant of an early device start ([`EARLY`]) at the value it was made with, and clears the plant
/// when it drops, on return and on unwind, so no later call on the thread runs under it.
#[cfg(test)]
pub(crate) struct Early;

#[cfg(test)]
impl Early {
    pub(crate) fn set(early: bool) -> Self {
        EARLY.set(early);
        Self
    }
}

#[cfg(test)]
impl Drop for Early {
    fn drop(&mut self) {
        EARLY.set(false);
    }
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
pub(crate) mod tests;
