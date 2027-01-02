//! The closed set of ways one owner-process incarnation ends. Each incarnation acquires at most one tenure and
//! returns one [`Exit`]; a waiting standby may run one takeover per accepted nomination, and each that stops before
//! any device command returns it to its wait. [`Exit::parks`] splits the kinds: a parked process keeps running with no device and
//! rereads its role, and every other kind ends the process, whose next incarnation derives its role again from the
//! records. A process parks only behind a stop whose `Ok` covers every device of the custody it was handed, and
//! behind a connect that returned an attach error that custody names any controller the connect closure retained
//! (`incarnation::Held::Refused`), so the stop's proof is what holds a parked process to no device.
//! HOST-LOSS-KEEPS-VOLUME: no exit authorizes a replacement. [`Exit::Retire`] alone carries a flip request,
//! which no automatic step serves, and each parked kind keeps the volume, its generation and its records. The exit of
//! the recovery attempt is the incarnation's recorded outcome; a process leaving a park records no second one.

use crate::failover::retire::Target;
use crate::failover::{fresh, restart, single_reach};
use crate::storage::MetadataOutcome;

/// How one incarnation ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exit {
    /// A stop request, a signal or an acknowledged transfer ended a serving tenure or a wait, and the process ends
    /// ([`Exit::parks`] is false). `serve::Served::Ended` carries `Exit::Stopped` beside the shut-down owner's parts.
    Stopped,
    /// The tenure, the wait or the recovery attempt ended for a cause the next incarnation resolves from the records.
    /// The process ends, and its next incarnation derives its role from the records alone and runs that role's
    /// sequence, or the wait of a standby or unnamed role; no cause carries a role across incarnations.
    Rerun(Rerun),
    /// When the sequence holds without requesting a flip, `recovery` identifies the shard record's last known
    /// `(g, owner, E)`. The holds are DEVICE-FAILURE-HOLD and RECORDED-HOLDER-HOLD. The process ends, and the next
    /// incarnation's sequence judges the records again. [`bring_up`](super::serve::bring_up) holds at the tenure's
    /// own `(g, owner, E)` when its bootstrap or replay ended short of `Live` with no flip request, a deposing status
    /// included. For `MetadataOutcome::ForeignFormat` with `authority.state` outside `{State::Withdrawn,
    /// State::Closed}`, `serve::short_of_live` returns [`Exit::Retire`] at the tenure's target, and [`Exit::Fault`]
    /// where the authority's basis is `Basis::Record`.
    Held {
        recovery: Target,
    },
    /// The process ends, and the exit carries no retirement request (ROLE-BOUND).
    Deposed,
    /// A flip request at `target`, the `(g, owner, E)` the request names. A sequence refusal that requests the flip
    /// ends `Retire`, and so does a bring-up whose authority stands `State::Withdrawn` with a flip request. A
    /// bring-up whose volume
    /// another build formatted (`MetadataOutcome::ForeignFormat`) ends `Retire` at the tenure's own `(g, owner, E)`
    /// while its authority stands, except on the record basis, where `serve::short_of_live` returns
    /// [`Exit::Fault`]. On `Retire`, the process parks and retains the volume, leaving the flip request pending.
    Retire(Target),
    /// A sequence refused with neither a flip request nor a hold, or with a hold that recurs on every rerun: a
    /// suffix-only record, a named checkpoint the volume's layout cannot hold, nobody holding the reservation
    /// beside recorded registrants, or a coverage page that fails
    /// the fencing checks (a malformed page, a record that does not decode, no record, or a newer fence that is no
    /// activated session), and a `C_page` below the encoded empty page. The process parks until its role changes,
    /// or, behind a shared-reach restart's refusal of a named checkpoint the layout cannot hold or of such a
    /// `C_page`, until a read of the restart role returns a record that passes the checks of
    /// `restart::completable`.
    /// A takeover that stopped ends no incarnation: its standby stays in the wait. A restart's refusal of its
    /// host-local record parks the same way, except an unreadable record, which reruns as [`Rerun::Records`], and a
    /// retained refusal, which requests the flip and parks as [`Exit::Retire`].
    Refused(Refusal),
    /// The role read found the volume retired ([`Role::Retired`](super::Role::Retired)). The process parks.
    Retired,
    Fault(String),
}

impl Exit {
    /// Whether the exit asks for a park. A process that parks keeps running, holds no device and rereads its role
    /// once per view period, and leaves with [`Rerun::RoleChanged`] when the role changed, with
    /// [`Rerun::Records`] when a role read fails on a withdrawn store client, with [`Rerun::Unwound`] when a role
    /// read unwinds, and with [`Exit::Stopped`] on its stop request.
    /// That is not kept yet in one case: a park over a live attachment entry of its own holds its caller's
    /// controller and port, each stopped and still attached, until the park ends.
    /// A park whose role read shows the process's own attachment entry ended or gone leaves with
    /// [`Rerun::RoleChanged`] as well, ahead of the role's judgment, and the release behind it detaches what the
    /// stop proved stopped (ENDED-HOLDS-NOTHING in `unattached`). A restart's or a single-reach sequence's
    /// refusal of such an entry (`Local::Ended`) asks for a park by its kind, and the incarnation's driver runs
    /// none behind it: the process ends behind its proven stop (`unattached::refused`).
    /// [`Exit::Retire`], [`Exit::Refused`] and [`Exit::Retired`] ask for one; every other kind ends the process.
    /// An incarnation parks behind such an exit only behind a stop that is proven and with its store client, and
    /// its result says whether a park ran (`incarnation::Ending::left`). The proof is the `Ok` of the caller's
    /// stop, which covers every device of the custody the stop was handed: behind a connect that returned an
    /// attach error that includes any controller the connect closure retained.
    /// After a park takes a parked status for another shard's name, `Err(VolumeMismatch::ForeignShard)` keeps it parked, and any other `volume_state(record, volume)` result on a successful role read ends it with [`Rerun::RoleChanged`].
    /// The park behind a shared-reach restart's refusal of a shard record that no host can complete on leaves the
    /// same way at its first read of the restart role over a record that passes the checks of
    /// `restart::completable` (ONE-EXIT in `incarnation`).
    pub fn parks(&self) -> bool {
        match self {
            Self::Retire(_) | Self::Refused(_) | Self::Retired => true,
            Self::Stopped | Self::Rerun(_) | Self::Held { .. } | Self::Deposed | Self::Fault(_) => {
                false
            }
        }
    }
}

/// Why an incarnation ends so that the next one reruns its sequence from step 1. A rerun reuses nothing of the
/// ending incarnation: its session comes from its own acknowledged write (`NoEpochReuse`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rerun {
    /// The serving tenure's attach lost its device (`net::Owner::lost`). A controller event is one cause: the driver
    /// refuses every later submit, so the volume loses its device at its next command.
    ControllerEvent,
    /// The serving tenure's volume ended its metadata `MetadataFailed` (`net::Owner::volume_metadata_outcome`), which
    /// closes the storage's admission until the next attach.
    Metadata,
    /// The serving tenure's own receive returned its transport closed (`net::Owner::transport_closed`), on a turn
    /// that read the owner unpoisoned and no loss of its volume's device. The owner ends its tenure at the first
    /// such receive, since `DatagramError::Closed` is final for a receive. The burst logic returns it for a link
    /// that is down behind a failed restart and for a link that is lost alike, and the owner cannot tell the two.
    /// The turn names the exit and the tenure serves no more. The incarnation ends once its teardown returns the
    /// owner's parts: behind a lost link whose device holds a live request's transmit the closed owner stays
    /// blocked, and no parts come back (`serve::Served::Kept` once the caller's patience ends). The next
    /// incarnation derives its role again, over the transport its own caller builds.
    PortClosed,
    /// The serving tenure withdrew because a Report showed a recorded pair of another host holding the reservation,
    /// and its authority had observed no later tenure. While the shard record still names this host owner at its
    /// tenure, the next incarnation's same-host restart preempts the holder through its lineage arm after its own
    /// acknowledged bump; a record that moved on gives that incarnation another role.
    RecordedHolder,
    /// The owner entered the serving turn already poisoned (`net::Owner::poisoned`): an earlier turn of it unwound
    /// outside the serving loop, where neither `serve` nor a caller that steps its turns caught it.
    Poisoned,
    /// A serving turn, the owner's poll or the caller's duties, unwound and was caught, by `serve` or by a caller
    /// that steps `serve::turn` itself and calls `serve::unwound` behind it; or a job
    /// the tenure's duties submitted to the store lane completed as `host::lane::Done::Panicked`: the job unwound
    /// on the lane thread or that thread ended with the job outstanding, and the possibly-named set the job carried
    /// is lost. In builds whose panics unwind, a restart or fresh sequence that unwinds inside `recover` ends
    /// `Unwound`, and a bring-up turn that unwinds inside `bring_up` ends `Unwound`. So does a role read that
    /// unwinds, ahead of a sequence in `incarnation::begin` and in a park's or a standby's wait (`serve::wait_with`),
    /// and the caller's clock, lookup or vetting step that unwinds in `incarnation::begin` ahead of a sequence,
    /// and a standby's takeover that unwinds inside its run, the caller's connect among it (`recover::stand_by`).
    /// An unwind of what a standby's wait calls outside that run and its role reads ends no incarnation and
    /// leaves through `begin`: the view period, the witness clock, the step that persists the local record, a
    /// store request of the enrollment and the lookup of a peer's instance that a takeover asks ahead of its run.
    /// The incarnation's
    /// driver ends further unwinds this way, which its module lists (`incarnation`'s CAUSE-KEPT and
    /// STOP-BEFORE-WAIT).
    Unwound,
    /// A waiting standby's takeover refused and `Takeover::next` returned `takeover::Next::Restart`. The next
    /// incarnation reads its role. If the record names this host as owner, the incarnation runs the same-host
    /// restart. If the record still names the predecessor, the incarnation enters the standby wait. Each takeover
    /// conditions its write on the exact record version, so at most one takeover write can commit against that
    /// version.
    Takeover,
    Cleared,
    /// A waiting or parked process read a restart or fresh role other than the one it waited in.
    /// Once a park holds its parked status for another shard's name, a successful role read keeps it waiting while `volume_state(record, volume)` returns `Err(VolumeMismatch::ForeignShard)`, and every other `volume_state` result ends it with `RoleChanged`.
    /// A park behind a shared-reach restart's refusal of a shard record that no host can complete on ends with
    /// `RoleChanged` as well, at a read of the same restart role over a record that passes the checks of
    /// `restart::completable`: the role stands and the record changed, and the next incarnation runs the restart.
    /// Under the driver [`incarnate`](super::incarnation::incarnate) a park ends with `RoleChanged` as well at
    /// a role read whose volume record shows the process's own attachment entry ended or gone, whatever role
    /// that read names, and a start that waits with no device ends with it at the read that gives its host a
    /// live entry or a tenure (ENDED-HOLDS-NOTHING in `unattached`).
    RoleChanged,
    /// A process whose run began unsettled read a role that ends its wait or park.
    RoleUnsettled,
    /// An incarnation whose role read fails ends with `Records`: `role` returns the store error before any sequence
    /// starts, and that read issued no store write and touched no device. A restart or a fresh first acquisition
    /// ends with `Records` when a record read fails or its step-1 record names the other sequence. A restart also ends
    /// with `Records` when its host-local record is unreadable. A parked or waiting process ends with `Records` when a
    /// role read fails on a withdrawn store client, so the next incarnation reopens one from the durable watermark. If
    /// the client remains usable, the process stays parked or waiting. The next incarnation rereads the records.
    /// A start that waits with no device ends with `Records` as well at the read behind which its client's
    /// tally names an end of its store cycle (`unattached::wait`).
    Records,
    /// The serving tenure's authority withdrew or closed and `serve::ended` names no other exit for it: it requested
    /// no flip, observed no later tenure, and its cause is neither a planned exit nor a recorded holder nor, while
    /// open, an unheld reservation or an unverified registrant (`Cause::Unverified`) whose lapse no owner poll has
    /// verified (`Owner::lapse_verified`). A deposing command status is one such cause, and so is a verified or closed
    /// unverified withdrawal; the rerun is a new incarnation, never the withdrawn tenure resumed. The tenure's duties
    /// also end it `Withdrawn` (`host::duties::Duties::turn`): in any state of the authority, when a store-lane
    /// completion shows the store client withdrawn, or when a View finds the volume or shard record missing or
    /// undecodable and its poll names no exit; and when an owner poll's `Deposed` verdict finds no later tenure
    /// observed and no exit named by `serve::ended`, as under an open unheld, recorded-holder or unverified
    /// withdrawal. The next incarnation's sequence judges the records and the reservation again.
    /// A `Cause::HolderVolume` withdrawal, for a holder of another volume, ends in [`Exit::Fault`].
    Withdrawn,
    /// The serving tenure's authority withdrew for a planned exit (`Cause::Planned`), whether it is still open or
    /// closed, with no flip requested and no later tenure observed (`serve::ended`). A roll at the tenure's bound, an
    /// accepted restart request and a transfer whose write was never issued end `Planned` on the turn that withdraws,
    /// since the serving loop reads a withdrawn authority ahead of its stop flag. A submitted transfer keeps the
    /// withdrawn tenure polling with the stop flag read while it is outstanding: an acknowledged transfer ends
    /// [`Exit::Stopped`], a later tenure ends [`Exit::Deposed`], and a refused or unknown outcome ends `Planned` on
    /// the turn whose view, sent after that outcome, still names this tenure. The next incarnation derives its role
    /// from the records. If the records name this host as owner, a same-host restart opens the next tenure.
    Planned,
    /// The fresh path refused with no retirement request, and with no refusal that ends `Deposed`, reruns as
    /// `Records` or parks as `Refused`. The next incarnation's role read finds `E = 0` and runs the fresh path again,
    /// or finds `E = 1` once the bump committed and runs the same-host restart.
    Unactivated,
    /// `time_namespace::check` refused the process at the start of `incarnation::begin`, `recover::stand_by` or
    /// `serve::bring_up` (CHECK-FIRST of `time_namespace`). The end's cause carries the refusal, and the next
    /// incarnation's process makes the check again.
    TimeNamespace,
}

/// The check that refused a sequence, for [`Exit::Refused`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Restart(restart::Check),
    Fresh(fresh::Check),
    /// `recover::single_exit` and `incarnation::begin` build `SingleReach` from the `SingleReachCheck` that refused.
    /// `incarnation::begin` refuses ahead of the sequence, `recover::single_exit` maps the sequence's refusal.
    SingleReach(single_reach::SingleReachCheck),
    Device {
        outcome: MetadataOutcome,
        tenure: Target,
    },
}
