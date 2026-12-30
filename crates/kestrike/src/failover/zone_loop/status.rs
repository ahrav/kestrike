//! Each survey reports per-shard and zone-wide status for one tick.
//!
//! - ONE-STATE: every shard of the directory has exactly one [`ShardState`], and a shard whose need has no planned
//!   step and no enrollment in progress carries one [`Blocker`]. The planner takes the first state that holds, in this
//!   order: `Unobserved`, `Initial` for a shard with no record and no census slot, `RetirementRequested`
//!   (`RetirementRequested`), `ReplacementHeld` (`CorrelatedHold`) or `Replacing` from a receipt of a later
//!   generation, `LossUnconfirmed` (`LossUnconfirmed`), `Replacing`, `ReplacementHeld` or `ReplacementExhausted`
//!   (`ReplacementExhausted`) from a lost active volume, `VolumeImpaired` (`VolumeImpaired`), `LossUnconfirmed`
//!   for a record of `Instance` or `Attached` reach whose owner's report is stale or absent
//!   outside warm-up, `Initial` for a record at `E = 0`, `Protected` or `StandbyUnknown` (`LossUnconfirmed`) for a shard with no need, `OwnerUnknown`
//!   (`OwnerNotReady`), `NoCandidate` (`DeviceFailureHold`) from the device-hold guard, then `Enrolling`,
//!   `NoCandidate` or `Closed` (`AttachClosed`) from the enrollment. A shard whose named standby reads silent
//!   (SILENT-STANDBY in `plan`) carries `StandbySilent` from the device-hold guard on: it reads `Enrolling` where
//!   a host holds or takes its census slot, and `StandbySilent` in place of each other reading the device-hold
//!   guard, the enrollment or the tick's admission gives it. `Unobserved` carries `StoreUnavailable` for a
//!   store read failure and for a shard with a census slot but no record; a directory read failure leaves it without
//!   a blocker. When the enrollment yields `NoCandidate`, the shard carries `LossUnconfirmed`, `CensusFull`,
//!   `NoEligibleHost`, `Placement`, `DeviceFailureHold`, `PerHostCap` or `Headroom`. An `Enrolling` shard in phase
//!   `Recorded` carries `ControlPlaneUnavailable` while the volume listing is unavailable. An `Enrolling` shard with a
//!   step or a start to plan and no other blocker carries `ControlPlaneUnavailable` while its active volume's health
//!   is unknown, and the plan withholds that step. `Protected` and `Enrolling` otherwise carry
//!   the shard's host-side blocker, `RestartHeld`, `RecordedHolderHold`, `DeviceFailureHold` or `SelfSuspect`, in
//!   that order, when it has one. A
//!   `Protected` shard whose owner `plan::gone` reads gone carries `QuorumUnreachable` when its named standby's possible probers
//!   span fewer partitions than any detector quorum counts (QUORUM-PREMISE in `plan`), after the standby's own
//!   `SelfSuspect` and ahead of the owner-side holds of that owner's last report. A census slot host that reports the device-failure hold on the active volume gives its `Enrolling` shard
//!   `DeviceFailureHold`, after `ControlPlaneUnavailable` and ahead of the host-side blocker. A census slot host that
//!   displaces a live named standby (SLOT-HOST in `plan`) gives its `Enrolling` shard the blocker `Zone::choose`
//!   returns for that host, after `DeviceFailureHold` and ahead of the host-side blocker. An `Enrolling` shard in
//!   phase `Unreserved` whose reservation the plan withholds for a refused fresh need (FRESH-FIRST in `plan`)
//!   carries `CensusFull`, ahead of the host-side blocker. So does one whose entry the tick releases and whose start
//!   the in-flight limit or the start window leaves out after a charged fresh need took the in-flight unit or the
//!   start credit; a start past the in-flight limit whose new attach a hold or the full window would stop with a
//!   unit free is judged by that hold or window, as FRESH-FIRST states. When a hold or warm-up withholds an
//!   `Enrolling` shard's step, the plan's holds report it. A standby need's start whose new attach the zone host hold
//!   stops while the operator hold is off also carries `NoEligibleHost`, behind the host-side blocker.
//!   [`ZoneStatus::inflight`] counts the units in flight before the plan. For a start,
//!   `Zone::admit` counts those units and, ahead of the start, one for each fresh need it charged (FRESH-FIRST in
//!   `plan`) and one for each reservation it admitted, one the plan then withholds included; a start on a slot that
//!   holds a unit and whose host's attach the tick ends passes the limit and adds none. The start window stops a
//!   start whose new attach it does not hold yet: it counts the starts the loop holds inside the window and, ahead
//!   of the start, each new attach of a charged fresh need or an admitted reservation that it did not hold. The
//!   attach record and the attach request of a shard in phase `Reserved` or `Recorded` wait where its census slot
//!   asked for a unit and found none free (UNITS in `plan`): the slot gave its unit away or the loop had not read
//!   it, and the slots that kept theirs and those asked ahead of it, fresh need first, then by shard, hold the
//!   limit. When all units are held, a census slot waiting for a unit reports [`Limit::EnrollInflightMax`].
//!   While a deploy phase is open ([`ZoneStatus::gate`] reads `Some`), the plan also leaves out the start, the
//!   designation and the release of a shard that an unreleased transfer of the phase holds (TRANSFER-HOLD in
//!   `plan`), and the survey drops the designation of a host that the deploy gate counts in flight, or that another
//!   owner's unreleased transfer targets, for a shard whose owner host the gate counts in flight and the survey does
//!   not read lost (`deploy::withhold`). Either way the shard keeps the state and blocker `Zone::assess` gave it,
//!   and no member of [`Holds`] reports the step.
//!   An `Enrolling` shard in `EnrollPhase::Reserved` whose census slot host `Zone::opens` refuses carries
//!   `NoEligibleHost`, after `ControlPlaneUnavailable`, that host's `DeviceFailureHold` and the `refused` blocker
//!   `Zone::choose` returns for a displacing slot host.
//!   A standby need for which `self.slots.bound(shard)` returns `true` reads `NoCandidate` (`MoveBound`), ahead of
//!   `OwnerUnknown` (`OwnerNotReady`) in the planner's order.
//! - EXPOSURE: [`Exposure`] holds one clock per shard, and only
//!   [`ZoneLoop::survey`](crate::failover::zone_loop::ZoneLoop::survey) opens or closes one: a survey opens a
//!   `Shared` shard's clock when it reads the shard without a live named standby whose pair is enrolled for its live
//!   attach of the active volume, or with one that reads silent (SILENT-STANDBY in `zone_loop::silent`), and closes
//!   it when it reads the shard with one that does not. A survey that assesses a record of
//!   `Instance` or `Attached` reach closes the shard's clock in every state `Zone::assess` gives the shard
//!   (`Zone::protected` in `plan`). A survey that reads the shard `Initial` removes its clock; a `Shared` shard at
//!   `E = 0` that an earlier
//!   rule of ONE-STATE reads in another state, such as `VolumeImpaired`, runs its clock as any other `Shared` shard
//!   does. A survey that leaves the shard `Unobserved` preserves the clock's state: an open clock keeps counting and
//!   can cross the target. Strictly past `standby_target_us` the shard reads overdue. Each admission of a directory,
//!   by a survey or by a call of [`ZoneLoop::observe`](crate::failover::zone_loop::ZoneLoop::observe) alone, drops
//!   the clock of every shard the directory leaves out and changes no other clock, so a live named standby that
//!   `observe` alone reads closes no clock. The clocks live in process memory: each loop starts with an empty set of
//!   clocks, and [`ZoneStatus::started_us`] holds the caller's elapsed time at the loop's first survey.

use std::collections::BTreeMap;

use crate::failover::identity::Split;
use crate::failover::loss::Phase;
use crate::failover::records::Host;
use crate::failover::report::status::{Class, positions};
use crate::failover::retire::Target;
use crate::failover::rollout::GateReading;
use crate::failover::standbys::{Closed, Need};
use crate::failover::zone_loop::config::CapBelowShards;
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::observe::{Completeness, HostView, Source};
use crate::net::ownership::Shard;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnrollPhase {
    /// The census lists no slot for the shard at its current target under a host that is not lost.
    Unreserved,
    /// The census slot names the host; the active volume's record holds no live attach of it.
    Reserved,
    /// The volume record holds the host's live attach; the host's instance is absent from the volume's attachment
    /// listing, or the listing is unavailable.
    Recorded,
    /// The listing shows the attachment; the host has not enrolled its pair.
    Attached,
    /// The volume record enrolls the host's pair; the shard record does not name it standby.
    Enrolled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShardState {
    /// A `Shared` record names a standby whose host reads live and has a live attach of the active volume with its
    /// pair enrolled for that attach, or the record states `Instance` or `Attached` reach at `E > 0` while its
    /// owner's report is fresh or the loop is in warm-up. A `Shared` row in this state carries `Closed::EntryCap`
    /// while the owner's attach is live and the active volume's record has no row for a mark the takeover fence
    /// owes (`Zone::fence_capped`), with `Blocker::AttachClosed` unless QUORUM-PREMISE names the row beside a lost
    /// owner.
    Protected,
    /// The store holds no shard record and the census no slot for the shard, or the record is at `E = 0`.
    Initial,
    /// Enrollment covers the standby need, the fresh-host need, and the attach request of a named standby whose
    /// instance a complete listing of the active volume omits.
    Enrolling {
        need: Need,
        phase: EnrollPhase,
        host: Host,
    },
    /// The need has no host to enroll; the blocker names the filter or the evidence that left none.
    NoCandidate,
    /// `Closed` applies when either condition holds:
    /// - [`Closed::reserving`] names a bound, or a pending receipt's flip is owed the row the attach would take, for
    ///   the host of the shard's current census slot, or for every candidate host that reached the attach check when
    ///   the shard has no current slot;
    ///   the slot's host, or the lowest-numbered such candidate, names the cause. A stale slot's live incumbent
    ///   that has not failed is the one candidate, so its bound names the cause. Each host classified as `Closed`
    ///   needs a new attach that the active volume blocks, or holds an unpaired live attach that cannot enroll: the
    ///   recorded pairs reach the pair cap, or its derived key is absent or held by a recorded pair. Or its attach
    ///   leaves the volume's record no row for a mark the takeover fence owes.
    /// - The active volume's record blocks census reservations: it is neither fresh nor active, or its provisioned
    ///   origin changed. Such a shard names no cause.
    Closed,
    /// The shard has no need, and the host of its named standby, which holds a live attach of the active volume with
    /// its pair enrolled, reads unknown or in conflict.
    StandbyUnknown,
    /// The shard's named standby, whose host reads live and holds a live attach of the active volume with its pair
    /// enrolled, is silent: no report of that host the loop accepted inside the bound holds the standby's wait
    /// entry for the shard and the active volume (SILENT-STANDBY in `zone_loop::silent`). No host holds or takes
    /// the shard's census slot in its place, and the standby stays named.
    StandbySilent,
    StandbyUnhealthy,
    /// The owner's host reads unknown or in conflict while the shard needs a standby.
    OwnerUnknown,
    VolumeImpaired,
    /// `LossUnconfirmed` applies when either condition holds:
    /// - The active volume reads lost and its loss is unconfirmed: beside another impaired or lost volume before
    ///   `VolumeJudgement::confirmed`, or alone in a view that is incomplete this tick or whose
    ///   `VolumeJudgement::streak` is below `loss_run(loss_ticks)`.
    /// - The record states `Instance` or `Attached` reach, so its owner's host alone reaches the device, and that
    ///   host's report is stale or absent outside warm-up.
    LossUnconfirmed,
    Replacing {
        phase: Phase,
    },
    /// The replacement waits on the correlated-loss hold.
    ReplacementHeld,
    /// The active volume is lost at the last generation a replacement can activate.
    ReplacementExhausted,
    /// The owner's entry for the active volume at the record's tenure requests a flip.
    RetirementRequested,
    /// The survey could not read the shard's records, or the directory, from the source.
    Unobserved(Source),
}

impl ShardState {
    /// The serving class this state fixes whatever the owner's entry reads, the first rules of the reconciler
    /// status's ONE-CLASSIFICATION: `Silent` for an unread shard, `Fresh` at `E = 0`, `Cold` for a lost active
    /// volume's replacement, held replacement or exhausted generation, and `Blocked` for a retirement request, an
    /// impaired volume or an unconfirmed loss; `None` when the builder's owner rules decide: a lost owner, then the
    /// owner's entry from a fresh report, then `Silent`.
    pub fn class(&self) -> Option<Class> {
        match self {
            Self::Unobserved(_) => Some(Class::Silent),
            Self::Initial => Some(Class::Fresh),
            Self::Replacing { .. } | Self::ReplacementHeld | Self::ReplacementExhausted => {
                Some(Class::Cold)
            }
            Self::RetirementRequested | Self::VolumeImpaired | Self::LossUnconfirmed => {
                Some(Class::Blocked)
            }
            Self::Protected
            | Self::Enrolling { .. }
            | Self::NoCandidate
            | Self::Closed
            | Self::StandbyUnknown
            | Self::StandbySilent
            | Self::StandbyUnhealthy
            | Self::OwnerUnknown => None,
        }
    }

    pub(crate) fn retires_or_replaces(&self) -> bool {
        matches!(
            self,
            Self::RetirementRequested | Self::Replacing { .. } | Self::ReplacementHeld
        )
    }
}

/// A `Blocker` identifies why the planner withholds a step for a shard's need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocker {
    /// The shard needs a new census slot, and the census already lists `population_cap` shards including this plan's
    /// reservations; or the plan withholds the shard's re-reservation so its entry's release admits a fresh need; or
    /// the plan releases the shard's entry and leaves its re-reservation out, because a fresh need charged for a
    /// freed place took the in-flight unit or the start credit that re-reservation needed.
    CensusFull,
    /// The zone has zero live, active non-owner hosts, or `Zone::opens` refuses every live candidate for a new
    /// attach, including the census slot's own host, or the zone host hold blocks a standby need's new attach
    /// while the operator hold is off.
    NoEligibleHost,
    AttachClosed,
    /// Every remaining candidate lacks recovery or attachment headroom.
    Headroom,
    ControlPlaneUnavailable,
    /// The store failed a read of the shard's records, or holds no shard record for a shard the census names.
    StoreUnavailable,
    SelfSuspect,
    /// The owner's entry reports the recorded-holder hold.
    RecordedHolderHold,
    DeviceFailureHold,
    VolumeImpaired,
    CorrelatedHold,
    RetirementRequested,
    /// A host or volume the need depends on reads unknown, in conflict or lost with its loss unconfirmed
    /// (`ShardState::LossUnconfirmed`): the named standby, a census slot's host, the active volume, or the owner of
    /// a record of `Instance` or `Attached` reach.
    LossUnconfirmed,
    ReplacementExhausted,
    OwnerNotReady,
    /// Every candidate shares the owner's partition or color.
    Placement,
    /// Every candidate holds `standbys_per_host_max` census entries, counting for an entry that adds to the host's
    /// entries and displaced designations those designations and the tick's unread shards, or `host_roles_max` roles.
    /// A designation is displaced while the shard's census entry names another host and the named standby holds a
    /// live attach of the active volume.
    PerHostCap,
    QuorumUnreachable,
    /// The owner's report holds the diagnostic entry of a restart held after a bump whose reply is unknown at the
    /// record's tenure or one attempt below it (HELD-RESTART-MATCH in `observe`), so the shard is unserved until the
    /// owner's next incarnation restarts and serves, a standby takes it over or an operator acts.
    RestartHeld,
    /// `ZoneLoop::silent` returned the shard for the survey. The row carries it through the enrollment of a
    /// successor, until the record names another standby.
    StandbySilent,
    ForeignVolume,
    StandbyStalled,
    /// `MoveBound` applies when the shard needs a standby and `walk.count >= MOVES_MAX`.
    MoveBound,
    OwnerRetired,
}

impl Blocker {
    /// The number of blockers.
    pub const COUNT: usize = 24;

    /// Every blocker, at its [`Blocker::position`].
    pub const ALL: [Self; Self::COUNT] = [
        Self::CensusFull,
        Self::NoEligibleHost,
        Self::AttachClosed,
        Self::Headroom,
        Self::ControlPlaneUnavailable,
        Self::StoreUnavailable,
        Self::SelfSuspect,
        Self::RecordedHolderHold,
        Self::DeviceFailureHold,
        Self::VolumeImpaired,
        Self::CorrelatedHold,
        Self::RetirementRequested,
        Self::LossUnconfirmed,
        Self::ReplacementExhausted,
        Self::OwnerNotReady,
        Self::Placement,
        Self::PerHostCap,
        Self::QuorumUnreachable,
        Self::RestartHeld,
        Self::StandbySilent,
        Self::ForeignVolume,
        Self::StandbyStalled,
        Self::MoveBound,
        Self::OwnerRetired,
    ];

    /// The blocker's position in [`Blocker::ALL`], the closed table the reconciler status counts blockers by. The
    /// exhaustive match binds one of [`Blocker::COUNT`] positions per variant, so a new blocker compiles only with a
    /// longer table.
    pub const fn position(self) -> usize {
        let [
            census_full,
            no_eligible_host,
            attach_closed,
            headroom,
            control_plane_unavailable,
            store_unavailable,
            self_suspect,
            recorded_holder_hold,
            device_failure_hold,
            volume_impaired,
            correlated_hold,
            retirement_requested,
            loss_unconfirmed,
            replacement_exhausted,
            owner_not_ready,
            placement,
            per_host_cap,
            quorum_unreachable,
            restart_held,
            standby_silent,
            foreign_volume,
            standby_stalled,
            move_bound,
            owner_retired,
        ] = positions::<{ Self::COUNT }>();
        match self {
            Self::CensusFull => census_full,
            Self::NoEligibleHost => no_eligible_host,
            Self::AttachClosed => attach_closed,
            Self::Headroom => headroom,
            Self::ControlPlaneUnavailable => control_plane_unavailable,
            Self::StoreUnavailable => store_unavailable,
            Self::SelfSuspect => self_suspect,
            Self::RecordedHolderHold => recorded_holder_hold,
            Self::DeviceFailureHold => device_failure_hold,
            Self::VolumeImpaired => volume_impaired,
            Self::CorrelatedHold => correlated_hold,
            Self::RetirementRequested => retirement_requested,
            Self::LossUnconfirmed => loss_unconfirmed,
            Self::ReplacementExhausted => replacement_exhausted,
            Self::OwnerNotReady => owner_not_ready,
            Self::Placement => placement,
            Self::PerHostCap => per_host_cap,
            Self::QuorumUnreachable => quorum_unreachable,
            Self::RestartHeld => restart_held,
            Self::StandbySilent => standby_silent,
            Self::ForeignVolume => foreign_volume,
            Self::StandbyStalled => standby_stalled,
            Self::MoveBound => move_bound,
            Self::OwnerRetired => owner_retired,
        }
    }
}

const _: () = {
    let mut at = 0;
    while at < Blocker::COUNT {
        assert!(
            Blocker::ALL[at].position() == at,
            "Blocker::ALL lists each blocker at its position"
        );
        at += 1;
    }
};

/// `Limit` identifies the admission bound delaying a shard's step on this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// The shard's start opens a new attach, and the start window holds `attach_starts_per_window` starts inside
    /// `attach_window_us`.
    AttachStartsPerWindow,
    /// The admission counted `enroll_inflight_max` units ahead of the shard's start, or the shard's census slot
    /// requested a unit after all units were held.
    EnrollInflightMax,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Holds {
    /// Warm-up ends when the settle time since startup has elapsed and the loop has had, from each source, one
    /// call that read it whole: the reports, the instance listing, the volume listing, and for the store a call it
    /// answered every read of (`Observation::answered`), where a shard's record, a lookup or a receipt reread that
    /// does not decode, and an absent record of a shard's active, spare or later-generation replacement volume,
    /// count as answered and a census that does not decode does not.
    pub warm_up: bool,
    /// The lost or unknown hosts of the directory's zone that the directory has not retired, draining hosts included,
    /// outnumber the hosts of that zone's largest placement partition (`Directory::largest_partition`, which leaves
    /// retired hosts out), and the zone's lost or unknown active hosts exceed the configured fraction `host_hold` of
    /// its active hosts.
    pub zone_host: bool,
    pub operator: bool,
}

/// `VerdictCounts` counts every host of the directory's zone by its verdict for the tick, retired hosts as lost. The
/// totals merge the two cohorts [`Holds::zone_host`] reads: its partition test counts the lost or unknown hosts the
/// directory has not retired, and its fraction counts the lost or unknown active hosts against the active hosts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VerdictCounts {
    pub live: usize,
    pub lost: usize,
    pub conflict: usize,
    pub unknown: usize,
}

impl VerdictCounts {
    pub fn of(hosts: &[HostView]) -> Self {
        let mut counts = Self::default();
        for host in hosts {
            let count = match host.verdict {
                HostEvidence::Live => &mut counts.live,
                HostEvidence::Lost => &mut counts.lost,
                HostEvidence::Conflict => &mut counts.conflict,
                HostEvidence::Unknown => &mut counts.unknown,
            };
            *count += 1;
        }
        counts
    }
}

/// The clock of one shard's time without service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unserved {
    pub counted_us: u64,
    /// Whether the shard is down and `counted_us` exceeds the unserved bound.
    pub past: bool,
    /// Whether this survey read the shard.
    pub judged: bool,
}

/// The owner changes the loop counts for an unserved shard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moved {
    pub count: u32,
    /// The loop time of the last counted change.
    pub last_us: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShardStatus {
    pub shard: Shard,
    pub state: ShardState,
    pub blocker: Option<Blocker>,
    /// The limit the shard's reservation, attach record or attach request waits behind on this tick.
    pub limit: Option<Limit>,
    /// The `(g, owner, E)` of the shard's census slot, when the plan read the shard's records and the census lists
    /// a slot for it.
    pub target: Option<Target>,
    /// The bound the shard's active volume stands at for the host the plan judged, when the plan reads the shard
    /// [`ShardState::Closed`] for that reason, or `EntryCap` on a `Protected` or an `Enrolling` row that waits for a
    /// row of the volume's record (`zone_loop::plan::ShardPlan::closed`).
    pub closed: Option<Closed>,
    /// The age of the shard's open exposure clock, `Some(0)` on the tick that opens it, and `None` while the clock is
    /// closed.
    pub exposure_us: Option<u64>,
    /// The open exposure is strictly past `standby_target_us`.
    pub overdue: bool,
    /// `Some` means the loop holds a clock for the shard.
    pub unserved: Option<Unserved>,
    /// The shard's counted owner changes while it is unserved.
    pub moved: Option<Moved>,
    /// `range` identifies range 1, the follower of a split volume.
    pub range: Option<Split>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneStatus {
    /// One row per shard of the plan, ascending.
    pub shards: Vec<ShardStatus>,
    /// The census length, `None` when the census was unread.
    pub census: Option<usize>,
    pub cap: usize,
    /// The configured cap is below the shard count of the last directory this loop admitted.
    pub cap_below: Option<CapBelowShards>,
    /// The enrollments in flight before this tick's plan admits a start, at most `enroll_inflight_max`: one for each
    /// directory-listed shard whose census slot holds an in-flight unit (UNITS in `plan`). For a shard whose records
    /// the survey read, that is a slot `Zone::holds_slot` passes that kept its unit or asked and found one free;
    /// for a shard it left unread or found without a record, a slot that kept its unit and whose host does not read
    /// lost. The count
    /// leaves out the reservations this tick's plan admits. `None` when the tick read no directory or no census.
    pub inflight: Option<usize>,
    /// The shard and host of each unit the tick's admission counted against `enroll_inflight_max`: the census
    /// slots `inflight` counts, by shard, then each fresh need the plan charged and each reservation it admitted,
    /// in admission order.
    pub holders: Option<Vec<(Shard, Host)>>,
    /// If the directory read fails or is refused, `operator` retains the last admitted directory's hold and
    /// `zone_host` is false.
    pub holds: Holds,
    /// The verdict counts, present when this tick admitted a directory and formed host verdicts.
    pub verdicts: Option<VerdictCounts>,
    pub complete: Completeness,
    /// [`ZoneView::unnamed`](crate::failover::zone_loop::observe::ZoneView::unnamed) of the tick's observation,
    /// `None` without one.
    pub unnamed: Option<u32>,
    pub unjudged: u32,
    /// The deploy gate's state and reason at the loop's last deploy phase, `None` while the phase is not open.
    pub gate: Option<GateReading>,
    /// `owed` counts the entries in the zone loop's `replace::Owed` at survey time.
    pub owed: usize,
    /// The survey's sequence number in this loop, 1 for the first survey.
    pub tick: u64,
    /// The caller's elapsed time at the loop's first survey.
    pub started_us: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Exposure {
    since: BTreeMap<Shard, u64>,
    // Each entry pairs the shard's last observed target with the time of the first consecutive observation of
    // that target.
    owners: BTreeMap<Shard, (Target, u64)>,
    served: BTreeMap<Shard, Served>,
    parked: BTreeMap<Shard, (Target, u64)>,
    turns: BTreeMap<Shard, u64>,
}

#[derive(Debug, Clone, Copy)]
struct Served {
    target: Target,
    /// `since_us` is [`Service::read_us`] of the first survey that read the owner serving at `target`, or the
    /// `since_us` that [`Exposure::dated`] keeps from an earlier tenure of the same owner and generation.
    since_us: u64,
    /// `held` names the standby whose nomination of the owner a survey read while that standby's last report
    /// advance lay at or before `since_us`.
    held: Option<Host>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Service {
    pub target: Target,
    /// The standby the shard record names.
    pub standby: Option<Host>,
    /// `Some` where the owner's entry reads serving at `target`: the loop time of the owner's last report
    /// advance, or the loop time of its baseline report where the loop has stamped no advance.
    pub read_us: Option<u64>,
    /// The loop time of the standby's last report advance (`HostView::advanced_us`).
    pub advanced_us: Option<u64>,
    /// `prior_us` dates the standby report advance preceding `advanced_us`: `advanced_us - gap_us` when
    /// `HostView::gap_us` is `Some`, or `advanced_us` when it is `None`.
    pub prior_us: Option<u64>,
    /// `nominated` records whether the standby nominates the record's owner.
    pub nominated: bool,
}

impl Exposure {
    pub fn observe(&mut self, shard: Shard, protected: bool, now_us: u64) -> Option<u64> {
        if protected {
            self.since.remove(&shard);
            self.turns.remove(&shard);
            return None;
        }
        let since = *self.since.entry(shard).or_insert(now_us);
        Some(now_us.saturating_sub(since))
    }

    pub fn of(&self, shard: Shard, now_us: u64) -> Option<u64> {
        let since = self.since.get(&shard)?;
        Some(now_us.saturating_sub(*since))
    }

    pub fn owned_us(&self, shard: Shard, target: Target, now_us: u64) -> u64 {
        match self.owners.get(&shard) {
            Some(&(kept, since_us)) if kept == target => since_us,
            _ => now_us,
        }
    }

    pub fn own(&mut self, shard: Shard, target: Target, now_us: u64) {
        let since_us = self.owned_us(shard, target, now_us);
        self.owners.insert(shard, (target, since_us));
    }

    /// Returns the entry whose `since_us` dates `reading.target`: the entry of that target, or the entry of an
    /// earlier tenure of the same owner and generation whose `held` names `reading.standby`, where
    /// `reading.prior_us <= since_us`.
    fn dated(&self, shard: Shard, reading: &Service) -> Option<Served> {
        let owner = |target: Target| (target.generation, target.owner);
        let earlier = |kept: &Served| {
            kept.held.is_some()
                && kept.held == reading.standby
                && owner(kept.target) == owner(reading.target)
                && reading.prior_us.is_some_and(|at_us| at_us <= kept.since_us)
        };
        let kept = self.served.get(&shard).copied();
        kept.filter(|kept| kept.target == reading.target || earlier(kept))
    }

    /// For a serving owner, `wait` returns the dating entry, the service date, and the END-WAIT result.
    fn wait(&self, shard: Shard, reading: &Service) -> Option<(Option<Served>, u64, bool)> {
        let read_us = reading.read_us?;
        let kept = self.dated(shard, reading);
        let since_us = kept.map_or(read_us, |kept| kept.since_us);
        let waits = reading.advanced_us.is_some_and(|at_us| at_us <= since_us);
        Some((kept, since_us, waits))
    }

    /// END-WAIT: returns `true` while the owner's entry reads serving and the standby's last report advance lies
    /// at or before the service date.
    pub(super) fn waits(&self, shard: Shard, reading: &Service) -> bool {
        (self.wait(shard, reading)).is_some_and(|(_, _, waits)| waits)
    }

    pub(super) fn serve(&mut self, shard: Shard, reading: &Service) {
        if let Some((kept, since_us, waits)) = self.wait(shard, reading) {
            let held = (waits && reading.nominated).then_some(reading.standby);
            let served = Served {
                target: reading.target,
                since_us,
                held: held.flatten().or(kept.and_then(|kept| kept.held)),
            };
            self.served.insert(shard, served);
        }
    }

    pub(super) fn parked_us(&self, shard: Shard, target: Target, now_us: u64) -> u64 {
        let held = self.parked.get(&shard).filter(|(kept, _)| *kept == target);
        held.map_or(now_us, |&(_, since_us)| since_us)
    }

    pub(super) fn park(&mut self, shard: Shard, target: Target, refused: bool, now_us: u64) {
        let since_us = self.parked_us(shard, target, now_us);
        match refused {
            true => drop(self.parked.insert(shard, (target, since_us))),
            false => drop(self.parked.remove(&shard)),
        }
    }

    pub fn turn(&self, shard: Shard) -> Option<u64> {
        self.turns.get(&shard).copied()
    }

    pub fn took(&mut self, shard: Shard, now_us: u64) {
        self.turns.insert(shard, now_us);
    }

    pub fn retain(&mut self, listed: impl Fn(Shard) -> bool) {
        self.since.retain(|&shard, _| listed(shard));
        self.owners.retain(|&shard, _| listed(shard));
        self.served.retain(|&shard, _| listed(shard));
        self.parked.retain(|&shard, _| listed(shard));
        self.turns.retain(|&shard, _| listed(shard));
    }
}
