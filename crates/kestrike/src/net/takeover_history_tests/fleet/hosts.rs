//! Each host runs the production `host::agent::Agent`. Once a round the agent reads the host's process statuses and
//! the heartbeats and probe messages [`HostLinks`] carried to it, and every `REPORT_ROUNDS` rounds it seals a report.
//! The agent revalidates each nomination its detector published and addresses the witness to the named shard's
//! standby process. The fleet queues the witness with the agent turn's time; the host loop takes it from the queue
//! once that round has ended, and the process reads it on its own host's clock one round earlier than the loop's
//! round, so a witness taken at once reads in the round it arrived and one that waited reads a round later for each
//! round it waited. One view period of `host::stand_by` reads its role, accepts or lets lapse the witness at that time
//! and runs the takeover to its end or refusal in one turn. The new tenure then loads warm over later turns beside
//! the host's other bring-ups in progress (`Fleet::rises`), and at the load's start each other shard its host serves
//! is offered one GET, so the host log counts the GETs a loading host's shards serve while the load runs.
//!
//! [`HostLinks`]: super::faults::HostLinks

use std::collections::BTreeSet;
use std::num::NonZeroU64;

use crate::failover::arbiter::{ArbiterBounds, Clock};
use crate::failover::detect::DetectBounds;
use crate::failover::detect::beat::{self, BeatError, BeatKey};
use crate::failover::detect::host::{Reading, Revalidated, SyncBounds, WatchBounds, WatchRefusal};
use crate::failover::detect::probe::{self, Message, ProbeError, ProbeKey};
use crate::failover::loss::Phase;
use crate::failover::records::{self, Host, Reach, ShardRecord, VolumeId};
use crate::failover::report::Phase as OwnerPhase;
use crate::failover::report::{self, BuildIdentity, Gauge};
use crate::host::HostGate;
use crate::host::agent::{Agent, HostSample, Inputs as AgentInputs, Keys, Synced};
use crate::host::link::{Inbound, Run, Status as LinkStatus};
use crate::host::time_namespace::Source;
use crate::oracle::Tenure;
use crate::storage::store::sim::{Faulted, MemLog, Shared};
use crate::storage::store::{Client, Key};
use crate::storage::warm_sim::share_of;

use super::super::super::client::SessionState;
use super::super::ROUND_US;
use super::super::closed_end::placed;
use super::faults::{Action, Effect, Episode, Faults, Pattern, Read, Trigger};
use super::reconcile::{REPAIR_SETTLE_ROUNDS, Reclaim, ReconcilerActor, Repair, Status};
use super::zones::ZONE_DOWN_ROUNDS;
use super::{Fleet, Flight, Live, Plant, Purpose, Recovered, Slots, Stopped};
use crate::failover::standbys::{Need, Zone};
use crate::failover::zone_loop::directory::{
    Color, DerivedKey, Directory, DirectoryState, HostEntry, HostProjection, Listing, Placement,
};
use crate::failover::zone_loop::evidence::InstanceState;
use crate::failover::zone_loop::status::Blocker;

const H: u64 = ROUND_US;
pub(crate) const REPORT_ROUNDS: u64 = 10;
pub(crate) const TAIL_ROUNDS: u64 = 60;
pub(super) const HORIZON_ROUNDS: u64 = 4_000;
pub(crate) const HANDOFF_GRACE_ROUNDS: u64 = 100;
pub(super) const PAUSE_ROUNDS: u64 = 240;
/// The member the standby-silence scenario pauses, H5, which stands by for s2 and s4 and owns nothing.
pub(crate) const SILENT_MEMBER: usize = 5;
/// The census-full scenario's s5, the shard of cell 5.
pub(crate) const CENSUS_FULL_SHARD: u32 = 6;
const DETECT_HOSTS: usize = 12;
/// The attachment slots of every fleet instance.
const ATTACH_SLOTS: u64 = 64;
/// The build identity every fleet agent's reports carry.
const AGENT_BUILD: BuildIdentity = BuildIdentity {
    era: records::ERA,
    digest: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fallback {
    Intact,
    Damaged,
    Publishing,
}

impl Fallback {
    pub(crate) fn damaged(self) -> bool {
        self != Self::Intact
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scenario {
    Restarts,
    /// `Reaches` runs the restarts from [`Scenario::Restarts`] with the per-cell volume reach selected by
    /// [`Scenario::reach`].
    Reaches,
    HostLoss,
    /// H0 and H1, the hosts of one partition, crash at once. Two suspects stay below the host agent's self-suspicion
    /// threshold (`host::agent::SELF_SUSPECT`, 3), so the standbys take the lost shards over.
    PartitionLoss,
    /// H3, H4 and H5 lose their links to H0 for 30 rounds while H2 still reaches it. Each of the three suspects H0,
    /// and its probers answer DEAD from two partitions and ALIVE from H2, whose reply vetoes the cycle.
    FalseSuspicion,
    OwnerPause,
    OwnerIsolation,
    /// The reconciler actors run over the boot census with no fault.
    Settle,
    /// H0's loss of [`Scenario::HostLoss`], then the reconciler re-enrolls standbys.
    Reenroll,
    /// H0's loss of [`Scenario::Reenroll`], whose crash ends each registration of H0 as well
    /// ([`Scenario::unregisters`]), and H0 stays lost. Nobody then holds the volumes of H0's three shards: each named
    /// standby's takeover refuses `Holder` behind its record write, and its successor's restart refuses
    /// `Check::Unheld` and parks on a status that it publishes to the end of the run. No takeover serves such a
    /// volume and the zone loop names no blocker for it, so the run's settle verdict fails.
    UnheldLoss,
    /// H5, standby of s2 and s4 and owner of none, crashes.
    StandbyLoss,
    /// H5, standby of s2 and s4 and owner of none, pauses for [`PAUSE_ROUNDS`] rounds: its reports stop while the
    /// zone double lists its instance running with healthy checks, and then it resumes.
    StandbySilent,
    /// H0 and H3 crash, so s0, s1 and s3 need a fresh host.
    DoubleLoss,
    /// H0 and H4 crash, and H4 returns [`QUORUM_DOWN_ROUNDS`] rounds later, with the reconciler running. While H4 is
    /// down, the possible probers of s2's standby H5 stand in one partition, (H2, H3), so the zone loop names s2's
    /// blocker `quorum-unreachable` (QUORUM-PREMISE in `failover::zone_loop::plan`); once H4 returns, H5's agent
    /// gathers its quorum and H5 takes s2 over. The witnesses bind to H4's outage: a `quorum-unreachable` run of s2's
    /// status rows that starts while H4 is down, and H5's first recovery of s2, the takeover's, whose session became
    /// active after H4's return. The blocker witness also bounds the shards: s2 is the one shard whose blocker
    /// entered `quorum-unreachable`, since each other lost shard's standby keeps probers in two partitions.
    QuorumLoss,
    /// H3 crashes once H0's tenures acknowledge and returns two rounds later, and its restart's bump of s3 times out
    /// with no commit: the restart ends `Exit::Held` with the bump's unknown store outcome, which H3's reports carry
    /// on s3's `Held` entry (`unknown-recovery-write`). H3's host then reads unhealthy, and s3's named standby, H0,
    /// takes s3 over. No reconciler runs.
    UnknownBump,
    /// With the reconciler running and no other fault, the first report H2 seals once every shard booted reaches the
    /// zone loop with its tag altered ([`Action::ForgeReport`]): the loop refuses it and counts the refused tag
    /// (`report-forged`), and H2's next report reaches it intact.
    Forged,
    /// With the reconciler running, the zone double lists s0's volume attached to one more instance, which no host
    /// runs ([`Action::AttachForeign`]): s0's owner reads the listing foreign (`enumeration-foreign`), withdraws with
    /// a flip request and parks, and s0 carries `RetirementRequested`.
    ForeignAttach,
    /// With the reconciler running and no other fault, the loop's next read of s0's shard record once every shard
    /// booted returns the record as another store instance holds it, under another namespace
    /// ([`Action::ReconcilerRead`]).
    ReconcilerNamespace,
    /// As [`Scenario::ReconcilerNamespace`], with the read returning the record's version before its last. In both the
    /// loop's store client withdraws (`store-instance-change-reconciler`, `store-regression-reconciler`), the tick's
    /// status names the alarm, and the loop's incarnation ends as the reconciler service ends its run with exit 3;
    /// the next incarnation, the operator's restart, opens a new client over the same watermark.
    ReconcilerRegressed,
    /// H0 and H1 crash, as in [`Scenario::PartitionLoss`], with the reconciler running. The reconciler designates new
    /// standbys after the takeovers.
    PartitionRepair,
    /// s5 starts with no standby under a census cap of five; H4 crashes once s5's reservation refused `Full`, and H3
    /// once s5's `Fresh` need refused `Full` too.
    CensusFull,
    /// s2's volume holds a third attach, of H1; H0 and H5 crash.
    AttachSurvivor,
    /// s2's volume holds a third attach, of H1; H0, H1 and H5 crash.
    AttachClosed,
    /// An unknown registrant joins s0's reservation.
    Foreign,
    /// H0's loss under two reconciler actors over one census. Reconciler 1's actuation runs inside reconciler 0's
    /// census read at reconciler 0's first reservation after the loss; both then repair the needs the loss left.
    Racing,
    Crash(super::reconcile::CrashCell),
    /// s3's volume stalls and the control plane reports it impaired to the end of the run; the stall clears after
    /// [`STALL_ROUNDS`] rounds.
    Impaired,
    /// s3's volume stalls for [`BRIEF_ROUNDS`] rounds and the control plane reports it impaired for
    /// [`IMPAIRED_ROUNDS`] rounds. The stall ends in a hold: the standby is nominated while the owner's host reads
    /// held, and each nomination, on the record ahead of the restart's bump, is refused `Stale`.
    ImpairedBrief,
    /// The faults of [`Scenario::ImpairedBrief`], with each running host rereading its zone's shard records every
    /// [`REREAD_ROUNDS`] rounds.
    ImpairedReread,
    /// s3's volume stalls for [`STALL_ROUNDS`] rounds while the control plane reports it healthy.
    Stall,
    /// s3's volume is lost with every other volume healthy.
    LostAlone,
    /// s3's volume is lost while the control plane reports s4's volume impaired; the operator releases the hold
    /// [`RELEASE_ROUNDS`](super::volumes::RELEASE_ROUNDS) rounds after it latched, as [`release_due`] states.
    Correlated,
    /// s3's volume is lost with every other volume healthy; once its replacement receipt is written the control plane
    /// reports s4's volume impaired, and the operator releases the hold
    /// [`RELEASE_ROUNDS`](super::volumes::RELEASE_ROUNDS) rounds after the create step latched it.
    CorrelatedLate,
    /// s0's volume is lost on `tiny` and reconciler 0 crashes at the cell's write.
    Replace(super::volumes::ReplaceCell),
    /// On `tiny`, H0 crashes once every shard has booted and returns [`CANDIDATE_DOWN_ROUNDS`] rounds later.
    DeposedCandidate,
    /// Every host of zone 1 of `az` stops for [`ZONE_DOWN_ROUNDS`] rounds and returns.
    ZoneLoss,
    /// The zone loss of [`Scenario::ZoneLoss`] while the control plane reports each volume of zone 1 impaired.
    ZoneImpaired,
    /// H3 crashes and H0 takes s3 over; every host of zone 1 then stops and returns, H3 among them, since H3's own
    /// crash heals during the outage.
    ZoneDeposed,
    /// H0's loss of [`Scenario::Reenroll`]; inside the census read of loop 0's first designation after the loss,
    /// another writer moves that shard's census slot to another running host.
    SlotMoved,
    /// H0, H1 and H2 of `trio`, the hosts of its largest partition, crash at once. Three suspects reach the host
    /// agent's self-suspicion threshold (`host::agent::SELF_SUSPECT`), so no takeover starts (FC12).
    PartitionLossAt,
    /// The loss of [`Scenario::PartitionLossAt`] with the reconciler running. Self-suspicion holds the standbys'
    /// nominations until the reconciler's designation for s2 removes the lost H2 from s2's record, and the standbys
    /// may take over once that designation commits.
    PartitionRepairAt,
    /// H0's loss of [`Scenario::HostLoss`]; the serving duties of s4's boot tenure (cell [`DUTY_CELL`], on H2) meet a
    /// store timeout on one of their writes, which commits or not as the cell says.
    StoreUnknown(Unknown),
    /// H0's loss of [`Scenario::HostLoss`]; the coverage write of s4's boot tenure times out with its commit, and the
    /// re-read of that page returns the page's first version, whose fence lies below the tenure's own.
    PageRegressed,
    /// H0's loss of [`Scenario::HostLoss`]; once s4's boot tenure acknowledged its INVALIDATE, its next record view
    /// reads the shard record's version before the last.
    RecordRegressed,
    /// H0's loss of [`Scenario::HostLoss`], with the record view of s4's acknowledged boot tenure reading its shard
    /// record as another store instance holds it: the current version under another namespace. The duties' store
    /// client withdraws for the store-instance change, which s4's entry reports (`store-instance-change`); the
    /// tenure ends `Rerun(Withdrawn)`, and the same host's next incarnation recovers s4 at the next attempt.
    RecordNamespace,
    SharedStall,
    /// A deploy wave on `az`: each zone loop's deploy phase admits planned restarts by color under a cap of `hosts`
    /// hosts in flight per zone and hands each to its owner process as a sealed request ([`super::waves`]).
    Wave {
        hosts: u8,
    },
    /// The deploy wave of [`Scenario::Wave`] on `az` with one more event, which [`WaveCase`] names.
    WaveCase(WaveCase),
    /// The planned handoff of [`HANDOFF_CELL`] on the small layout with one reconciler: the serving owner
    /// transfers the shard to its named standby, whose wait reads the restart role and whose next incarnation
    /// serves through the lineage arm.
    Handoff,
    /// [`Scenario::Handoff`] with the target's attach ended inside the transfer: the target's restart refuses and
    /// parks, every agent takes the scaled restart grace, and the host the zone loop designates takes the shard
    /// over.
    HandoffEnded,
    /// s5 starts with no standby under a census cap of five and no fault, so its `Standby` need refuses `CensusFull`
    /// while it serves; the run stays settled until a reconciler status counts s5 served with no standby past the
    /// zone's standby target.
    PastTarget,
    /// The planned handoff on `small`: once the run has booted, the zone loop's deploy phase
    /// admits a `Handoff` command for [`HANDED`] and hands the transfer to H0's owner process as a sealed request
    /// ([`super::waves`]). H0's serving duties drain, publish, seal, certify, withdraw and write the transfer to H5,
    /// the shard's named standby, and H5's wait reads its role and restarts through the lineage arm, while H0's two
    /// other shards keep serving.
    PlannedHandoff,
    /// The planned handoff of [`Scenario::PlannedHandoff`] with its target's attach ended inside the transfer: the
    /// duty store ends H5's live attach of the shard's volume just before the transfer write commits, and every host
    /// agent's restart grace is [`HANDOFF_GRACE_ROUNDS`] rounds.
    PlannedHandoffEnded,
    /// The planned handoff of [`Scenario::PlannedHandoff`] under one fault cell of
    /// [`super::handoff_faults::HandoffFault`].
    HandoffFault(super::handoff_faults::HandoffFault),
    /// The scenario combines [`Scenario::PlannedHandoff`] with a release wave.
    /// Each host sets its agent's staleness bound to [`STALE_ROUNDS`](super::waves::STALE_ROUNDS) rounds.
    HandoffWave {
        /// `control_handoff` returns early while fewer than `round` rounds have passed since the hosts started.
        round: u8,
    },
    /// H5, standby of s2 and s4, crashes; once the loop reserved a replacement standby, zone 1's control plane goes
    /// down for [`PLANE_ROUNDS`](super::degraded::PLANE_ROUNDS) rounds, and H0 crashes inside the outage.
    PlaneOutage,
    /// The reconciler's store requests fail for [`FAULT_ROUNDS`](super::degraded::FAULT_ROUNDS) rounds, and H5,
    /// standby of s2 and s4 and owner of none, crashes as the outage starts.
    StoreOutage,
    /// Each store request of the reconciler is charged [`LATENCY_ROUNDS`](super::degraded::LATENCY_ROUNDS) rounds
    /// for [`FAULT_ROUNDS`](super::degraded::FAULT_ROUNDS) rounds, and H5 crashes as the window opens.
    StoreLatency,
    /// H5, standby of s2 and s4, crashes; from the round the loop recorded the attach of H4, the host it reserved as
    /// s4's standby, H4's store requests fail for [`STUCK_ROUNDS`](super::degraded::STUCK_ROUNDS) rounds, so H4's
    /// instance attaches and its pair never enrolls.
    EnrollOutage,
    /// Once every owner acknowledged its workload, the store requests of every tenure's serving duties fail for
    /// [`FAULT_ROUNDS`](super::degraded::FAULT_ROUNDS) rounds while each shard serves GETs, publishes a FILL and holds
    /// two INVALIDATEs (`degraded::ServingLog`).
    ServingOutage,
    /// The serving phase of [`Scenario::ServingOutage`] while each store request of the serving duties is charged
    /// [`LATENCY_ROUNDS`](super::degraded::LATENCY_ROUNDS) rounds, which the duties' next turn waits.
    ServingLatency,
    /// The serving phase of [`Scenario::ServingOutage`] while each write of the serving duties times out with its
    /// commit, so its reply is unknown.
    ServingUnknown,
    /// H3 crashes once every owner acknowledged its workload and returns before a suspicion, and restarts s3 under
    /// the cell's store fault (`restarting::Cell`).
    Restart(super::restarting::Cell),
    /// H0 crashes once every owner acknowledged its workload, and H5's takeover of s2 meets the cell's store fault
    /// (`restarting::Takeover`).
    Takeover(super::restarting::Takeover),
    /// Successive owners of s2's retained volume, as the cell (`successive::Cell`) scripts them.
    Successive(super::successive::Cell),
    /// Sixteen rounds of fault episodes on `large` that the run's root draws from the legal profile (`cycles`).
    Cycles,
    /// s3's volume holds the metadata prefix of an earlier build's layout under a whole `0x8003` root, and its record
    /// names the boot checkpoint when `warm` and no checkpoint otherwise. The boot restart of s3 refuses the volume's
    /// format at its root probes (`ForeignFormat`) and parks as `Retire` with no write; once that process raised its
    /// request (the cell's count of flip requests), the operator serves it through RB-retirement exit B
    /// ([`Action::Retire`]): a spare on the named standby's host, the flip to it and the refused volume's retirement,
    /// after which the standby's fresh activation formats the spare and serves s3 from a cold start. The operator
    /// reads the host's request and not the zone loop's status: the fleet publishes no entry for a bring-up that
    /// parked with `Retire`, so the loop names no blocker for s3, and no run of this scenario exercises the loop's
    /// reading of a `foreign-format` entry, which `failover::zone_loop`'s survey test holds.
    EarlierFormat {
        warm: bool,
    },
    /// H0 of `az` pauses for [`PAUSE_ROUNDS`] rounds, its three shards taken over by their standbys, and resumes with
    /// its deposed tenures withdrawn; once it has run for [`RESUMED_ROUNDS`] rounds, every host of zone 1 stops for
    /// [`ZONE_DOWN_ROUNDS`] rounds and returns.
    ZonePaused,
    /// The warm earlier-format volume of [`Scenario::EarlierFormat`] under a shard seeded with no standby. s3's boot
    /// restart parks with its retirement request. `host::incarnation::settle` returns that request's parked status
    /// with its entry, which a driver's park publishes; the stepped fleet publishes no parked status of a request,
    /// so the request reaches no status row of the zone loop, and the scenario holds only under that silence: the
    /// loop reserves a standby for s3 and plans its attach record on the refused volume. At loop 0's first
    /// `RecordAttach` step of
    /// s3 the operator serves the request through RB-retirement exit B, with the spare on the host that step
    /// records, and the flip's shard write is delayed: the store parks it, its reply is unknown, and it applies
    /// behind the step's shard read and page-0 read and ahead of the step's volume write
    /// ([`Fleet::flip_across`](super::Fleet::flip_across)). The step's write commits the host's attach entry on the
    /// displaced volume, and the step returns no witness for it: its row waits `OwnerNotReady`
    /// (the obligation record `admitted-set-enrollment-is-not-ownership`: after its volume write commits, a
    /// standby's attach record reads the shard record again and returns no witness unless that record still names
    /// the volume active). The operator then retires the refused volume, and the spare's host starts s3 cold.
    StandbyAcrossFlip,
    ColdFallback(Fallback),
    /// The owner process of H0's first cell ([`KILLED`](super::supervised::KILLED), cell 0, whose shard a report
    /// prints as shard 1) is killed once H0's tenures
    /// acknowledged their workload: its tenure drops with no quiesce while H0 and its other two owners run on.
    /// The supervisor of the process reads the end under no label, hands the final status the process left over
    /// to the volume's cell, and its core starts the next incarnation with the next number; that incarnation
    /// restarts the shard on H0 and serves its retained set. No standby takes a shard over: H0's agent keeps reporting.
    /// The layout's two reconcilers run, as the scenario is none of those [`Scenario::repairs`] leaves out. The
    /// scenario's credit does not require its settle verdict to pass ([`Scenario::judges`]): one that is unrun or
    /// inconclusive holds no credit back, and one that fails fails the run, as in every scenario, apart from the
    /// unsettled rule in a run whose prober premise failed ([`Report::failures`](super::Report::failures)).
    SupervisedKill,
    /// The `HeldRing` witness requires another host to take over each shard in [`RING`] by round [`RING_ROUNDS`].
    HeldRing,
    SingleLoss(super::lost::Case),
}

/// The rounds H0 of [`Scenario::ZonePaused`] runs after its pause heals before its zone stops.
pub(crate) const RESUMED_ROUNDS: u64 = 200;

/// What a wave scenario adds to the plain wave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WaveCase {
    /// Caps of three hosts. Once zone 1's gate reads the first color done, H0's owner process runs a planned restart
    /// of s2 that no gate admitted, and the controller starts the second color once a report the loop read shows that
    /// exit. H3, a host of the second color, owns s3 with H0 its standby, and H0 owns s0 and s1 with H3 theirs; the
    /// exit runs on s2's entry, whose standby is H5, so no owner entry H3 stands by rolls and the exclusion rule
    /// alone holds H3 while H0 drains.
    Apart,
    /// s2 starts with no named standby, and zone 1's loop enrolls one during the run. H0 owns s2, so the gate holds
    /// H0 until s2's record names a standby whose pair is enrolled and whose report lists the shard.
    Unenrolled,
    /// s0's volume stalls once the boot tenure of s0 has ended its planned exit, so H0's restart of s0 holds at its
    /// first Report and H0 reports the admitted shard held.
    Refused,
    /// The first request of zone 1's deploy phase, the restart of s0, its canary shard, carries a deadline of one
    /// microsecond, so the planned exit of s0's boot tenure resumes in place on its deadline. The gate holds for the
    /// resumed exit and admits its one retry, on H0 and s0's unchanged tenure, once the retry backoff has passed; the
    /// retry's request carries the phase's deadline.
    Retried,
}

impl WaveCase {
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Apart => 1,
            Self::Unenrolled => 2,
            Self::Refused => 3,
            Self::Retried => 4,
        }
    }

    /// The gate's cap of hosts in flight per zone.
    pub(crate) fn hosts(self) -> u8 {
        match self {
            Self::Apart => 3,
            Self::Unenrolled | Self::Refused | Self::Retried => 1,
        }
    }
}

/// The cell whose boot tenure's serving duties the store-result scenarios fault: s4, owned by H2, which H0's loss
/// leaves untouched.
pub(crate) const DUTY_CELL: usize = 4;
/// The shard number of [`DUTY_CELL`], s4.
pub(crate) const DUTY_SHARD: u32 = DUTY_CELL as u32 + 1;
/// H2 of `small`, the owner of [`DUTY_CELL`]'s shard.
pub(crate) const DUTY_HOST: u64 = 1003;

/// A write of a tenure's serving duties: the shard record's Confirm, the suffix reservation of the tenure open, and
/// the coverage write of a held INVALIDATE, in the order a boot tenure's duties issue them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DutyWrite {
    Confirm,
    Reserve,
    Page,
}

impl DutyWrite {
    pub(crate) const ALL: [Self; 3] = [Self::Confirm, Self::Reserve, Self::Page];

    /// The writes of the duties' actor before this one.
    pub(crate) fn before(self) -> usize {
        Self::ALL
            .iter()
            .position(|&of| of == self)
            .expect("a duty write")
    }
}

/// One store-result cell: the duty write whose reply is unknown, and whether the timed-out write committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unknown {
    pub(crate) write: DutyWrite,
    pub(crate) commit: bool,
}

impl Unknown {
    /// Every cell: each write timed out with its commit, then without.
    pub(crate) fn all() -> Vec<Self> {
        let cells = DutyWrite::ALL.into_iter().flat_map(|write| {
            [true, false]
                .into_iter()
                .map(move |commit| Self { write, commit })
        });
        cells.collect()
    }

    pub(crate) fn code(self) -> u8 {
        (self.write.before() * 2 + usize::from(!self.commit)) as u8
    }

    pub(crate) fn name(self) -> String {
        let ending = if self.commit { "committed" } else { "lost" };
        format!("unknown-{:?}-{ending}", self.write).to_lowercase()
    }
}

/// The cell whose volume the volume scenarios of `small` fault: s3, owned by H3 with H0 its standby. H3 owns no other
/// shard.
pub(crate) const FAULTED: usize = 3;
/// The cell whose volume the correlated case impairs: s4, owned by H2.
pub(crate) const BESIDE: usize = 4;
/// The cell whose volume the exhausted-attach scenarios seed with a third attach: s2.
pub(crate) const ATTACH_CELL: usize = 2;
/// The cell whose volume [`Scenario::SharedStall`] stalls: s0, owned by H0 beside s1 and s2.
pub(crate) const SHARED: usize = 0;
/// The cell the handoff scenarios hand over: s6, owned by H4 with H1 its standby.
pub(crate) const HANDOFF_CELL: usize = 5;
/// The cell [`Scenario::PlannedHandoff`] hands over: shard 3, one of the three shards H0 owns, with H5 its named
/// standby.
pub(crate) const HANDED: usize = 2;
/// The rounds the cases of the fleet's rerun arm state ([`Fleet::held_rerun_rounds`]), the lost-alone case apart,
/// which adds a report period to them: eight to the ten of a report period ([`REPORT_ROUNDS`]), as the cap of the
/// production backoff, 8 s, stands to a report period of 10 s. The figure states rounds of the harness and no
/// seconds.
pub(crate) const HELD_RERUN_ROUNDS: u64 = 8;
pub(crate) const STALL_ROUNDS: u64 = 159;
pub(crate) const BRIEF_ROUNDS: u64 = 2;
pub(crate) const IMPAIRED_ROUNDS: u64 = 40;
/// The period, in host rounds, at which each running host of [`Scenario::ImpairedReread`] reads its zone's shard
/// records again: every round. The period is the harness's own and states nothing of a production agent's refresh.
pub(crate) const REREAD_ROUNDS: u64 = 1;
/// The rounds H4 stays down in [`Scenario::QuorumLoss`].
pub(crate) const QUORUM_DOWN_ROUNDS: u64 = 60;
/// The cell of s2, whose standby [`Scenario::QuorumLoss`] leaves without a quorum while H4 is down.
pub(crate) const QUORUM_CELL: usize = 2;
/// The rounds H0 stays down in [`Scenario::DeposedCandidate`].
pub(crate) const CANDIDATE_DOWN_ROUNDS: u64 = 40;

impl Scenario {
    /// The scenario's identity bytes: its code and a crash-table cell's code.
    pub(crate) fn code(self) -> [u8; 2] {
        let code = match self {
            Self::Restarts => 0,
            Self::HostLoss => 1,
            Self::PartitionLoss => 2,
            Self::FalseSuspicion => 3,
            Self::OwnerPause => 4,
            Self::OwnerIsolation => 5,
            Self::Settle => 6,
            Self::Reenroll => 7,
            Self::StandbyLoss => 8,
            Self::DoubleLoss => 9,
            Self::PartitionRepair => 10,
            Self::CensusFull => 11,
            Self::AttachSurvivor => 12,
            Self::AttachClosed => 13,
            Self::Foreign => 14,
            Self::Racing => 15,
            Self::Crash(_) => 16,
            Self::Impaired => 17,
            Self::ImpairedBrief => 18,
            Self::Stall => 19,
            Self::LostAlone => 20,
            Self::Correlated => 21,
            Self::CorrelatedLate => 26,
            Self::Replace(_) => 22,
            Self::DeposedCandidate => 53,
            Self::ZoneLoss => 23,
            Self::ZoneImpaired => 24,
            Self::ZoneDeposed => 25,
            Self::SlotMoved => 27,
            Self::StandbySilent => 28,
            Self::PartitionLossAt => 29,
            Self::PartitionRepairAt => 30,
            Self::StoreUnknown(_) => 31,
            Self::PageRegressed => 32,
            Self::RecordRegressed => 33,
            Self::RecordNamespace => 96,
            Self::SharedStall => 60,
            Self::Wave { .. } => 61,
            Self::WaveCase(_) => 62,
            Self::PlannedHandoff => 63,
            Self::PlannedHandoffEnded => 64,
            Self::HandoffFault(_) => 65,
            Self::HandoffWave { .. } => 66,
            Self::Reaches => 67,
            Self::Handoff => 34,
            Self::HandoffEnded => 35,
            Self::PastTarget => 36,
            Self::QuorumLoss => 37,
            Self::UnknownBump => 38,
            Self::Forged => 39,
            Self::ForeignAttach => 95,
            Self::ReconcilerNamespace => 97,
            Self::ReconcilerRegressed => 98,
            Self::PlaneOutage => 40,
            Self::StoreOutage => 41,
            Self::StoreLatency => 42,
            Self::EnrollOutage => 49,
            Self::ServingOutage => 43,
            Self::ServingLatency => 44,
            Self::ServingUnknown => 45,
            Self::Restart(_) => 46,
            Self::Takeover(_) => 47,
            Self::Successive(_) => 48,
            Self::Cycles => 80,
            Self::ZonePaused => 81,
            Self::EarlierFormat { .. } => 50,
            Self::StandbyAcrossFlip => 51,
            Self::ColdFallback(_) => 52,
            Self::SupervisedKill => 53,
            Self::ImpairedReread => 54,
            Self::HeldRing => 55,
            Self::UnheldLoss => 56,
            Self::SingleLoss(_) => 68,
        };
        let cell = match self {
            Self::Crash(cell) => cell.code(),
            Self::Replace(cell) => cell.code(),
            Self::StoreUnknown(cell) => cell.code(),
            Self::Wave { hosts } => hosts,
            Self::WaveCase(case) => case.code(),
            Self::HandoffFault(fault) => fault.code(),
            Self::HandoffWave { round } => round,
            Self::Restart(cell) => cell.code(),
            Self::Takeover(cell) => cell.code(),
            Self::Successive(cell) => cell.code(),
            Self::EarlierFormat { warm } => u8::from(warm),
            Self::ColdFallback(cell) => cell as u8,
            Self::SingleLoss(case) => case.code(),
            _ => 0,
        };
        [code, cell]
    }

    pub(crate) fn hosted(self) -> bool {
        !matches!(self, Self::Restarts | Self::Reaches)
    }

    /// Whether reconciler actors run.
    pub(crate) fn repairs(self) -> bool {
        if let Self::Successive(cell) = self {
            return cell.repairs();
        }
        !matches!(
            self,
            Self::Restarts
                | Self::Reaches
                | Self::HostLoss
                | Self::UnknownBump
                | Self::StoreUnknown(_)
                | Self::PageRegressed
                | Self::RecordRegressed
                | Self::RecordNamespace
                | Self::PartitionLoss
                | Self::PartitionLossAt
                | Self::FalseSuspicion
                | Self::OwnerPause
                | Self::OwnerIsolation
                | Self::ServingOutage
                | Self::ServingLatency
                | Self::ServingUnknown
                | Self::Restart(_)
                | Self::Takeover(_)
                | Self::ColdFallback(_)
        )
    }

    pub(crate) fn successive_cell(self) -> Option<super::successive::Cell> {
        match self {
            Self::Successive(cell) => Some(cell),
            _ => None,
        }
    }

    pub(crate) fn takeover_cell(self) -> Option<super::restarting::Takeover> {
        match self {
            Self::Takeover(cell) => Some(cell),
            _ => None,
        }
    }

    pub(crate) fn restart_cell(self) -> Option<super::restarting::Cell> {
        match self {
            Self::Restart(cell) => Some(cell),
            _ => None,
        }
    }

    /// Whether the scenario faults the serving duties' store and runs the serving phase of `degraded::ServingLog`.
    pub(crate) fn serving(self) -> bool {
        self.serving_fault().is_some()
    }

    /// `Some(period)` means each running host rereads its zone's shard records every `period` rounds. With
    /// `None`, `Fleet::reread_due` returns `false` on every turn.
    pub(crate) fn reread(self) -> Option<u64> {
        match self {
            Self::ImpairedReread => Some(REREAD_ROUNDS),
            _ => None,
        }
    }

    pub(crate) fn held_rerun(self) -> Option<u64> {
        match self {
            Self::Impaired => Some(HELD_RERUN_ROUNDS),
            _ => None,
        }
    }

    /// The store fault a serving scenario scripts over every cell's serving duties, which its window carries.
    pub(crate) fn serving_fault(self) -> Option<Action> {
        match self {
            Self::ServingOutage => Some(Action::Outage),
            Self::ServingLatency => Some(Action::Latency(super::degraded::LATENCY_ROUNDS)),
            Self::ServingUnknown => Some(Action::Unknown { commit: true }),
            _ => None,
        }
    }

    /// Refuses a shape the scenario's script cannot run: a reconciler scenario needs one zone outside the `az` and
    /// `large` layouts, the two-reconciler scenario two reconcilers, and a script that names hosts or cells by index
    /// the layout it indexes, `tiny` for an enrollment crash cell that is not fresh and a replacement crash cell, `az`
    /// for a zone script, `trio` for the two scripts that lose its largest partition, `large` for the drawn cycles
    /// and `small` for every other host or reconciler script, a fresh enrollment crash cell among them. A crash-table
    /// scenario, of enrollment or of replacement, needs one reconciler: `Fleet::aim` arms a cell only for
    /// reconciler 0. The drawn cycles need one or two reconcilers, since a drawn reconciler fault names one of its
    /// zone's reconcilers. A wave and a planned handoff need one reconciler: their loops run under
    /// `Controller::Serves`, and the fleet's controller opens and rebuilds the deploy phase of one loop a zone
    /// (`Fleet::control_open`).
    /// A hosted scenario needs at most `DETECT_HOSTS` hosts a zone, the placement bound `watch_bounds` gives each
    /// host's detector.
    pub(crate) fn admits(self, shape: &super::Shape) -> Result<(), super::bounds::Refused> {
        use super::bounds::Refused;
        use super::topology::Placing;
        if self.repairs() && shape.zones != 1 && !shape.placing.zoned() {
            return Err(Refused::Zones(shape.zones));
        }
        let reconcilers = match self {
            Self::Racing => Some(2..=2),
            Self::Crash(_) | Self::Replace(_) => Some(1..=1),
            // A drawn reconciler fault names one of its zone's reconcilers ([`super::cycles::Kind`]).
            Self::Cycles => Some(1..=2),
            // Every loop of a wave or a planned handoff is served, and the controller opens one a zone.
            _ if self.plans() => Some(1..=1),
            _ => None,
        };
        if reconcilers.is_some_and(|count| !count.contains(&shape.reconcilers)) {
            return Err(Refused::Reconcilers(shape.reconcilers));
        }
        if self.hosted() && shape.hosts as usize > DETECT_HOSTS {
            return Err(Refused::Hosts(shape.hosts));
        }
        let layout = match self {
            Self::Restarts | Self::Reaches | Self::Settle => None,
            Self::Crash(cell) if !cell.fresh => Some(Placing::Tiny),
            Self::Replace(_) => Some(Placing::Tiny),
            Self::DeposedCandidate => Some(Placing::Tiny),
            Self::ZoneLoss
            | Self::ZoneImpaired
            | Self::ZoneDeposed
            | Self::ZonePaused
            | Self::Wave { .. }
            | Self::WaveCase(_) => Some(Placing::Az),
            Self::PartitionLossAt | Self::PartitionRepairAt => Some(Placing::Trio),
            Self::Cycles => Some(Placing::Large),
            _ => Some(Placing::Small),
        };
        match layout {
            Some(placing) if shape.placing != placing => Err(Refused::Placing(shape.placing)),
            _ => Ok(()),
        }
    }

    /// The tenure slots a run allocates: the boot and the next tenure of each shard, and, in a reconciler scenario,
    /// `REPAIR_SLOTS` more per host for loads of shards the host is designated for during the run.
    pub(crate) fn tenures(self, shape: &super::Shape) -> u32 {
        let repair = match self.repairs() {
            true => u32::from(shape.zones)
                .saturating_mul(shape.hosts)
                .saturating_mul(super::REPAIR_SLOTS as u32),
            false => 0,
        };
        // The faulted boot tenure of a store-result scenario reruns on its host once its duties end at their exit.
        let rerun = u32::from(self.duty_faulted()) + self.fallback_slots();
        // A returning host restarts each shard it held on a slot of its own, beside the tenure its crash dropped.
        let returned = if self.returns() { shape.shards } else { 0 };
        (shape.shards.saturating_mul(2))
            .saturating_add(repair)
            .saturating_add(rerun)
            .saturating_add(returned)
    }

    pub(crate) fn fallback_slots(self) -> u32 {
        2 * u32::from(matches!(self, Self::ColdFallback(_)))
    }

    /// Whether the scenario's crashed owner returns to restart its shards, which takes one more slot per shard.
    pub(crate) fn returns(self) -> bool {
        self == Self::Successive(super::successive::Cell::Returning)
    }

    /// Whether the tenures' serving duties take planned requests: built with a capture policy, a link and the
    /// request intake over a storage clock that follows the round ([`super::waves`]).
    pub(crate) fn plans(self) -> bool {
        self.wave().is_some() || self.hands_off().is_some()
    }

    /// Whether the scenario runs the planned handoff, and whether its target's attach ends inside the transfer.
    pub(crate) fn hands_off(self) -> Option<bool> {
        match self {
            Self::PlannedHandoff | Self::HandoffFault(_) | Self::HandoffWave { .. } => Some(false),
            Self::PlannedHandoffEnded => Some(true),
            _ => None,
        }
    }

    /// The fault cell of a planned handoff.
    pub(crate) fn handoff_fault(self) -> Option<super::handoff_faults::HandoffFault> {
        match self {
            Self::HandoffFault(fault) => Some(fault),
            _ => None,
        }
    }

    /// The gate's cap of hosts in flight per zone in a wave scenario, and the scenario's case.
    pub(crate) fn wave(self) -> Option<(u8, Option<WaveCase>)> {
        match self {
            Self::Wave { hosts } => Some((hosts, None)),
            Self::WaveCase(case) => Some((case.hosts(), Some(case))),
            Self::HandoffWave { .. } => Some((1, None)),
            _ => None,
        }
    }

    /// Whether the scenario faults the serving duties of [`DUTY_CELL`]'s boot tenure.
    pub(crate) fn duty_faulted(self) -> bool {
        matches!(
            self,
            Self::StoreUnknown(_)
                | Self::PageRegressed
                | Self::RecordRegressed
                | Self::RecordNamespace
        )
    }

    pub(crate) fn reach(self, at: usize) -> Reach {
        match (self, at) {
            (Self::Reaches, 0) => Reach::Instance,
            (Self::Reaches, 1) => Reach::Attached,
            (Self::SingleLoss(case), at) => case.reach(at),
            _ => Reach::Shared,
        }
    }

    pub(super) fn disks(self) -> Vec<super::lost::Disk> {
        match self {
            Self::SingleLoss(case) => case.disks(),
            _ => Vec::new(),
        }
    }

    /// How the scenario seeds cell `at`.
    pub(crate) fn seed(self, at: usize) -> super::Seed {
        let reach = self.reach(at);
        let unenrolled = self == Self::WaveCase(WaveCase::Unenrolled) && at == super::waves::APART;
        let unnamed = self == Self::StandbyAcrossFlip && at == FAULTED;
        let standby = !(matches!(self, Self::CensusFull | Self::PastTarget) && at == 5)
            && !unenrolled
            && !unnamed
            && !super::topology::Knobs::now().bare.contains(&at)
            && reach == Reach::Shared;
        let third = matches!(self, Self::AttachSurvivor | Self::AttachClosed) && at == ATTACH_CELL;
        let earlier = match self {
            Self::EarlierFormat { warm } if at == FAULTED => Some((warm, false)),
            Self::StandbyAcrossFlip if at == FAULTED => Some((true, false)),
            _ => None,
        };
        let suffix = match self {
            Self::ColdFallback(cell) if at == FAULTED => Some(cell.damaged()),
            _ => None,
        };
        super::Seed {
            standby,
            third: third.then_some(1),
            keyed: self.repairs(),
            earlier,
            suffix,
            reach,
        }
    }

    /// Whether the scenario's loss leaves a need the loop reserves a census slot for, which F4's reservation witness
    /// reads. The third-host cell is one: the loop names s2's third standby after boot, on a slot it reserves once H5
    /// took s2 over. The drawn cycles are another: after a round that loses a host or moves a shard to its standby,
    /// the loop names a standby on a slot it reserves, and a run whose rounds leave it none to name, as host restarts
    /// alone do, reads the witness unrun. In a scenario outside the list the witness is not required: where the loop
    /// names no standby after boot, the boot census already lists every named standby.
    pub(crate) fn reserves(self) -> bool {
        matches!(
            self,
            Self::Reenroll
                | Self::UnheldLoss
                | Self::SlotMoved
                | Self::StandbyLoss
                | Self::HeldRing
                | Self::DoubleLoss
                | Self::QuorumLoss
                | Self::PartitionRepair
                | Self::PartitionRepairAt
                | Self::CensusFull
                | Self::AttachSurvivor
                | Self::AttachClosed
                | Self::Racing
                | Self::Crash(_)
                | Self::Cycles
                | Self::PlaneOutage
                | Self::StoreOutage
                | Self::StoreLatency
                | Self::EnrollOutage
                | Self::StandbyAcrossFlip
                | Self::DeposedCandidate
                | Self::Successive(super::successive::Cell::ThirdHost)
        )
    }

    /// Whether a host crash of the scenario ends each registration of that host.
    pub(super) fn unregisters(self) -> bool {
        self == Self::UnheldLoss
    }

    /// Whether the scenario's credit reads `verdict`; a failing verdict counts in every scenario.
    pub(crate) fn judges(self, verdict: &str) -> bool {
        if verdict == "census cap" && !self.reserves() {
            return false;
        }
        match self {
            Self::Restarts | Self::Reaches => true,
            Self::FalseSuspicion => !matches!(verdict, "volume kept" | "settle or blocker"),
            Self::HostLoss
            | Self::UnknownBump
            | Self::StoreUnknown(_)
            | Self::PageRegressed
            | Self::RecordRegressed
            | Self::RecordNamespace
            | Self::PartitionLoss
            | Self::PartitionLossAt
            | Self::OwnerPause
            | Self::OwnerIsolation
            | Self::SupervisedKill => verdict != "settle or blocker",
            Self::Restart(_) | Self::Takeover(_) => {
                !matches!(verdict, "settle or blocker" | "untouched shards")
            }
            Self::ColdFallback(_) => !matches!(
                verdict,
                "settle or blocker" | "untouched shards" | "volume kept"
            ),
            Self::Successive(cell) if !cell.repairs() => {
                !matches!(verdict, "settle or blocker" | "untouched shards")
            }
            Self::Settle
            | Self::Forged
            | Self::ReconcilerNamespace
            | Self::ReconcilerRegressed
            | Self::PastTarget
            | Self::Handoff
            | Self::HandoffEnded => verdict != "volume kept" && verdict != "untouched shards",
            Self::ServingOutage | Self::ServingLatency | Self::ServingUnknown => !matches!(
                verdict,
                "settle or blocker" | "untouched shards" | "volume kept"
            ),
            Self::ImpairedBrief
            | Self::ImpairedReread
            | Self::StandbySilent
            | Self::Foreign
            | Self::ForeignAttach => verdict != "untouched shards",
            Self::Cycles => verdict != "untouched shards",
            Self::Wave { .. }
            | Self::WaveCase(_)
            | Self::HandoffWave { .. }
            | Self::EarlierFormat { .. }
            | Self::StandbyAcrossFlip => {
                !matches!(verdict, "volume kept" | "untouched shards" | "retained set")
            }
            Self::PlannedHandoff | Self::PlannedHandoffEnded | Self::HandoffFault(_) => {
                !matches!(verdict, "volume kept" | "retained set")
            }
            _ => true,
        }
    }

    /// The scenario's fault script. A crash, a pause and a link episode scope hosts by member index. A store outage
    /// or latency may scope a reconciler by its index past the hosts, as `faults::Scope` states.
    pub(super) fn episodes(self, planted: bool) -> Vec<Episode> {
        let crash = |scope: Vec<usize>, trigger| Episode {
            trigger,
            scope,
            action: Action::Crash,
            heal: None,
        };
        let volume = |action, heal| Episode {
            trigger: Trigger::When(booted),
            scope: Vec::new(),
            action,
            heal,
        };
        let release = || Episode {
            trigger: Trigger::When(release_due),
            scope: Vec::new(),
            action: Action::Release(FAULTED),
            heal: None,
        };
        let zone_hosts: Vec<usize> =
            (0..super::topology::Placing::SMALL_PARTITIONS.len()).collect();
        let zone = |trigger| Episode {
            trigger,
            scope: zone_hosts.clone(),
            action: Action::Crash,
            heal: Some(ZONE_DOWN_ROUNDS),
        };
        let reconciler = super::topology::Placing::SMALL_PARTITIONS.len();
        let script = match self {
            Self::Restarts
            | Self::Reaches
            | Self::Settle
            | Self::PastTarget
            | Self::Wave { .. }
            | Self::PlannedHandoff
            | Self::PlannedHandoffEnded
            | Self::HandoffWave { .. } => Vec::new(),
            // The operator's act follows loop 0's survey and no trigger of the script: `Fleet::flip_across`.
            Self::StandbyAcrossFlip => Vec::new(),
            Self::HandoffFault(super::handoff_faults::HandoffFault::TargetDies) if !planted => {
                vec![crash(
                    vec![5],
                    Trigger::When(super::handoff_faults::target_due),
                )]
            }
            Self::HandoffFault(super::handoff_faults::HandoffFault::UnreadTakeover) if !planted => {
                vec![
                    Episode {
                        trigger: Trigger::When(super::handoff_faults::withdrawal_read),
                        scope: vec![reconciler],
                        action: Action::Outage,
                        heal: Some(super::handoff_faults::UNREAD_ROUNDS),
                    },
                    crash(
                        vec![0],
                        Trigger::When(super::handoff_faults::restarted_serves),
                    ),
                ]
            }
            Self::HandoffFault(_) => Vec::new(),
            Self::WaveCase(WaveCase::Apart) => Vec::new(),
            Self::WaveCase(WaveCase::Unenrolled | WaveCase::Retried) => Vec::new(),
            Self::WaveCase(WaveCase::Refused) => vec![Episode {
                trigger: Trigger::When(|fleet| fleet.planned_exit(SHARED)),
                scope: Vec::new(),
                action: Action::Stall(SHARED),
                heal: Some(STALL_ROUNDS),
            }],
            Self::Forged => vec![Episode {
                trigger: Trigger::When(booted),
                scope: vec![FORGED_MEMBER],
                action: Action::ForgeReport,
                heal: None,
            }],
            Self::PlaneOutage => vec![
                crash(vec![5], Trigger::When(booted)),
                Episode {
                    trigger: Trigger::When(super::degraded::replacement_reserved),
                    heal: Some(super::degraded::PLANE_ROUNDS),
                    ..super::degraded::window(Vec::new(), Action::PlaneOutage(1))
                },
                crash(
                    vec![0],
                    Trigger::When(|fleet| !fleet.degraded.down.is_empty()),
                ),
            ],
            Self::StoreOutage => vec![
                super::degraded::window(vec![reconciler], Action::Outage),
                crash(vec![5], Trigger::When(booted)),
            ],
            Self::StoreLatency => vec![
                super::degraded::window(
                    vec![reconciler],
                    Action::Latency(super::degraded::LATENCY_ROUNDS),
                ),
                crash(vec![5], Trigger::When(booted)),
            ],
            Self::EnrollOutage => vec![
                crash(vec![5], Trigger::When(booted)),
                Episode {
                    trigger: Trigger::When(super::degraded::attach_recorded),
                    scope: vec![super::degraded::STUCK_HOST],
                    action: Action::Outage,
                    heal: Some(super::degraded::STUCK_ROUNDS),
                },
            ],
            Self::ServingOutage | Self::ServingLatency | Self::ServingUnknown => {
                let fault = self.serving_fault().expect("a serving scenario's fault");
                vec![owners(fault)]
            }
            Self::Restart(cell) => restart_script(cell),
            Self::ColdFallback(_) => Vec::new(),
            Self::Takeover(cell) => takeover_script(cell),
            Self::Successive(cell) => super::successive::script(cell),
            // `Fleet::seeded` draws the script from the run's root.
            Self::Cycles => Vec::new(),
            Self::ZoneLoss => vec![zone(Trigger::When(booted))],
            Self::ZoneImpaired => {
                let impair = |at| Episode {
                    trigger: Trigger::When(|fleet| !fleet.zone_log.down.is_empty()),
                    scope: Vec::new(),
                    action: Action::Impair(at),
                    heal: Some(ZONE_DOWN_ROUNDS - 1),
                };
                let mut script = vec![zone(Trigger::When(booted))];
                script.extend((0..super::topology::Placing::SMALL.len()).map(impair));
                script
            }
            Self::ZoneDeposed => vec![
                Episode {
                    heal: Some(super::zones::DEPOSED_DOWN_ROUNDS),
                    ..crash(vec![FAULTED], Trigger::When(booted))
                },
                zone(Trigger::When(s3_taken_over)),
            ],
            Self::ZonePaused => vec![
                Episode {
                    trigger: Trigger::When(booted),
                    scope: vec![0],
                    action: Action::Pause,
                    heal: Some(PAUSE_ROUNDS),
                },
                zone(Trigger::When(h0_resumed)),
            ],
            Self::EarlierFormat { .. } => vec![Episode {
                trigger: Trigger::When(retirement_requested),
                scope: Vec::new(),
                action: Action::Retire(FAULTED),
                heal: None,
            }],
            Self::HostLoss
            | Self::StoreUnknown(_)
            | Self::PageRegressed
            | Self::RecordRegressed
            | Self::RecordNamespace => {
                vec![crash(vec![0], Trigger::When(acknowledged_on_h0))]
            }
            Self::UnknownBump => {
                let returns = Episode {
                    heal: Some(2),
                    ..crash(vec![3], Trigger::When(acknowledged_on_h0))
                };
                let bump = Episode {
                    action: Action::StoreWrite(crate::storage::store::sim::Arm::Timeout {
                        commit: false,
                    }),
                    heal: None,
                    ..returns.clone()
                };
                vec![returns, bump]
            }
            Self::HeldRing => {
                let returns = Episode {
                    heal: Some(2),
                    ..crash(vec![0, 3], Trigger::When(booted))
                };
                let bump = Episode {
                    action: Action::RestartArm(crate::storage::store::sim::Arm::Timeout {
                        commit: false,
                    }),
                    heal: None,
                    ..returns.clone()
                };
                vec![returns, bump]
            }
            Self::Reenroll => {
                let mut script = vec![crash(vec![0], Trigger::When(super::ended::loss_due))];
                if let Some(member) = super::ended::cut() {
                    script.push(Episode {
                        trigger: Trigger::When(super::ended::cut_due),
                        scope: vec![member],
                        action: Action::Partition,
                        heal: Some(PAUSE_ROUNDS),
                    });
                }
                script
            }
            Self::SlotMoved | Self::UnheldLoss => vec![crash(vec![0], Trigger::When(booted))],
            Self::SingleLoss(case) => case.script(),
            Self::StandbyLoss => {
                let mut script = vec![crash(vec![5], Trigger::When(booted))];
                if let Some(member) = super::held_attach::second() {
                    let due = Trigger::When(super::held_attach::second_due);
                    script.push(crash(vec![member], due));
                }
                script
            }
            Self::StandbySilent => vec![Episode {
                trigger: Trigger::When(|fleet| booted(fleet) && fleet.recon.silent_live),
                scope: vec![SILENT_MEMBER],
                action: Action::Pause,
                heal: Some(PAUSE_ROUNDS),
            }],
            Self::DoubleLoss => vec![crash(vec![0, 3], Trigger::When(booted))],
            Self::QuorumLoss => vec![
                crash(vec![0], Trigger::When(booted)),
                Episode {
                    heal: Some(QUORUM_DOWN_ROUNDS),
                    ..crash(vec![4], Trigger::When(booted))
                },
            ],
            Self::PartitionRepair => vec![crash(vec![0, 1], Trigger::When(booted))],
            Self::PartitionRepairAt => vec![crash(
                super::topology::Placing::TRIO_LOST.to_vec(),
                Trigger::When(booted),
            )],
            Self::CensusFull => vec![
                crash(vec![4], Trigger::When(|fleet| s5_decided(fleet, 1))),
                crash(vec![3], Trigger::When(|fleet| s5_decided(fleet, 2))),
            ],
            Self::AttachSurvivor => vec![crash(vec![0, 5], Trigger::When(booted))],
            Self::AttachClosed => vec![crash(vec![0, 1, 5], Trigger::When(booted))],
            Self::Foreign => vec![Episode {
                trigger: Trigger::When(booted),
                scope: Vec::new(),
                action: Action::Register(0),
                heal: None,
            }],
            Self::ForeignAttach => vec![Episode {
                trigger: Trigger::When(booted),
                scope: Vec::new(),
                action: Action::AttachForeign(0),
                heal: None,
            }],
            Self::ReconcilerNamespace | Self::ReconcilerRegressed => vec![Episode {
                trigger: Trigger::When(booted),
                scope: Vec::new(),
                action: Action::ReconcilerRead {
                    at: 0,
                    namespace: self == Self::ReconcilerNamespace,
                },
                heal: None,
            }],
            Self::Racing => vec![crash(vec![0], Trigger::When(booted))],
            Self::Crash(cell) if cell.fresh => vec![crash(vec![0, 3], Trigger::When(booted))],
            Self::Crash(_) => vec![crash(vec![1], Trigger::When(booted))],
            Self::Impaired => vec![
                volume(Action::Stall(FAULTED), Some(STALL_ROUNDS)),
                volume(Action::Impair(FAULTED), None),
            ],
            Self::ImpairedBrief | Self::ImpairedReread => vec![
                volume(Action::Stall(FAULTED), Some(BRIEF_ROUNDS)),
                volume(Action::Impair(FAULTED), Some(IMPAIRED_ROUNDS)),
            ],
            Self::Stall => vec![volume(Action::Stall(FAULTED), Some(STALL_ROUNDS))],
            Self::SharedStall => vec![volume(Action::Stall(SHARED), Some(STALL_ROUNDS))],
            Self::LostAlone => vec![volume(Action::LoseVolume(FAULTED), None)],
            Self::Correlated => vec![
                volume(Action::Impair(BESIDE), None),
                volume(Action::LoseVolume(FAULTED), None),
                release(),
            ],
            Self::CorrelatedLate => vec![
                volume(Action::LoseVolume(FAULTED), None),
                Episode {
                    trigger: Trigger::When(|fleet| fleet.receipt_now(FAULTED).is_some()),
                    scope: Vec::new(),
                    action: Action::Impair(BESIDE),
                    heal: None,
                },
                release(),
            ],
            Self::Replace(_) => vec![volume(Action::LoseVolume(0), None)],
            Self::DeposedCandidate => vec![Episode {
                heal: Some(CANDIDATE_DOWN_ROUNDS),
                ..crash(vec![0], Trigger::When(booted))
            }],
            Self::Handoff | Self::HandoffEnded => vec![Episode {
                trigger: Trigger::When(|fleet| {
                    booted(fleet) && fleet.cells[HANDOFF_CELL].waiting.is_some()
                }),
                scope: Vec::new(),
                action: Action::Handoff {
                    at: HANDOFF_CELL,
                    ended: self == Self::HandoffEnded,
                },
                heal: None,
            }],
            Self::PartitionLoss => vec![crash(vec![0, 1], Trigger::AtTime(1))],
            Self::PartitionLossAt => vec![crash(
                super::topology::Placing::TRIO_LOST.to_vec(),
                Trigger::AtTime(1),
            )],
            Self::FalseSuspicion => vec![Episode {
                trigger: Trigger::AtTime(1),
                scope: vec![3, 4, 5],
                action: Action::Drop(vec![0]),
                heal: Some(30),
            }],
            Self::OwnerPause => vec![Episode {
                trigger: Trigger::When(acknowledged_on_h0),
                scope: vec![0],
                action: Action::Pause,
                heal: Some(PAUSE_ROUNDS),
            }],
            Self::SupervisedKill => vec![Episode {
                trigger: Trigger::When(acknowledged_on_h0),
                scope: Vec::new(),
                action: Action::Kill(super::supervised::KILLED),
                heal: None,
            }],
            Self::OwnerIsolation => vec![Episode {
                trigger: Trigger::When(acknowledged_on_h0),
                scope: vec![0],
                action: Action::Partition,
                heal: Some(PAUSE_ROUNDS),
            }],
        };
        let loss = |episode: &Episode| {
            matches!(
                episode.action,
                Action::Crash | Action::Pause | Action::Kill(_)
            ) || episode.action == Action::Partition && episode.scope == [0]
        };
        (script.into_iter())
            .filter(|episode| !(planted && loss(episode)))
            .collect()
    }
}

/// s5's reservation refused `Full` `refusals` times, or a census lists s5 once H4 crashed `refusals - 1` times, and
/// every open loss has sent its drawn GETs, so no two episodes' GETs reach one peer together.
fn s5_decided(fleet: &Fleet<'_>, refusals: u32) -> bool {
    let s5 = fleet.cells[5].placement.shard;
    let listed = fleet
        .census_now(fleet.cells[5].placement.zone)
        .is_some_and(|census| census.slot(s5).is_some());
    let lost = u32::from(fleet.hosts[4].up == Up::Down);
    let sent = fleet.losses.iter().all(|loss| loss.episode.due.is_empty());
    sent && (fleet.recon.refused_full >= refusals || listed && lost + 1 >= refusals)
}

/// H0 has run for [`RESUMED_ROUNDS`] rounds since its pause healed, and every open loss has sent its drawn GETs.
fn h0_resumed(fleet: &Fleet<'_>) -> bool {
    let sent = fleet.losses.iter().all(|loss| loss.episode.due.is_empty());
    let resumed = fleet.resumed.iter().find(|(member, _)| *member == 0);
    sent && resumed.is_some_and(|&(_, at)| fleet.round >= at + RESUMED_ROUNDS)
}

/// The rounds after which the operator of [`Scenario::EarlierFormat`] reads s3's state with no request raised.
pub(crate) const RETIRE_READ_ROUNDS: u64 = 400;

/// A process of s3 parked with a retirement request, or [`RETIRE_READ_ROUNDS`] rounds passed with none, and every open
/// loss has sent its drawn GETs.
fn retirement_requested(fleet: &Fleet<'_>) -> bool {
    let sent = fleet.losses.iter().all(|loss| loss.episode.due.is_empty());
    let requested = fleet.cells[FAULTED].flip_requests >= 1;
    sent && (requested || fleet.round >= RETIRE_READ_ROUNDS)
}

/// H0 holds s3 with its takeover's tenure swept, and every open loss has sent its drawn GETs.
fn s3_taken_over(fleet: &Fleet<'_>) -> bool {
    let cell = &fleet.cells[FAULTED];
    let sent = fleet.losses.iter().all(|loss| loss.episode.due.is_empty());
    sent && cell.holder == 0 && cell.recoveries.len() >= 2
}

/// The operator's release is due: [`RELEASE_ROUNDS`](super::volumes::RELEASE_ROUNDS) rounds after a replacement
/// receipt was first read held or a create step first refused `Held`, and, while neither happened,
/// [`UNHELD_ROUNDS`](super::volumes::UNHELD_ROUNDS) rounds after the injector's last volume fault. The second arm reads
/// the injector's state alone, so a run whose hold never latches still reaches its release and the
/// create-before-release rule judges the provider's calls.
pub(super) fn release_due(fleet: &Fleet<'_>) -> bool {
    let volumes = &fleet.volumes;
    let (since, rounds) = match volumes.held_since {
        Some(held) => (Some(held), super::volumes::RELEASE_ROUNDS),
        None => (volumes.faulted_at, super::volumes::UNHELD_ROUNDS),
    };
    since.is_some_and(|since| fleet.round >= since + rounds)
}

/// The operator's release of the drawn cycles' volume loss is due: [`release_due`] with the injector's last loss of a
/// volume in place of its last volume fault, so a stall or an impairment before the loss starts no clock. The draw
/// admits one loss a run, so the last loss is the round's own.
pub(super) fn loss_release_due(fleet: &Fleet<'_>) -> bool {
    let volumes = &fleet.volumes;
    let Some(lost) = volumes.lost_at else {
        return false;
    };
    let (since, rounds) = match volumes.held_since {
        Some(held) => (held, super::volumes::RELEASE_ROUNDS),
        None => (lost, super::volumes::UNHELD_ROUNDS),
    };
    fleet.round >= since.saturating_add(rounds)
}

/// Every owner acknowledged its workload and, in every zone, the census covered every live named standby or the
/// loop left its warm-up.
pub(super) fn booted(fleet: &Fleet<'_>) -> bool {
    fleet.booted_all() && fleet.cells.iter().all(|cell| cell.acknowledged)
}

/// The store episode of an owner-fault scenario: `action` on the store actors of the serving duties of every cell of
/// `small`, from the first round every cell acknowledged its boot workload, healing
/// [`FAULT_ROUNDS`](super::degraded::FAULT_ROUNDS) later.
fn owners(action: Action) -> Episode {
    let cells = 0..super::topology::Placing::SMALL.len();
    let scope = cells.map(|at| super::duty_actor(at) as usize).collect();
    Episode {
        trigger: Trigger::When(|fleet| fleet.cells.iter().all(|cell| cell.acknowledged)),
        ..super::degraded::window(scope, action)
    }
}

fn restart_script(cell: super::restarting::Cell) -> Vec<Episode> {
    use super::restarting::{Cell, DOWN_ROUNDS};
    let down = |member, trigger, rounds| Episode {
        trigger,
        scope: vec![member],
        action: Action::Crash,
        heal: Some(rounds),
    };
    let acknowledged = |fleet: &Fleet<'_>| fleet.cells.iter().all(|cell| cell.acknowledged);
    let (member, rounds) = (super::ended::member(), super::ended::down());
    if super::ended::plain() {
        let crash = Trigger::When(acknowledged);
        let rounds = rounds.unwrap_or(DOWN_ROUNDS);
        return vec![down(member.unwrap_or(FAULTED), crash, rounds)];
    }
    assert!(
        member.is_none() && rounds.is_none(),
        "a case moves the crash, or sets its down time, for a plain restart alone"
    );
    let mut script = vec![down(FAULTED, Trigger::When(acknowledged), DOWN_ROUNDS)];
    let window = cell.window().map(|action| Episode {
        trigger: Trigger::When(acknowledged),
        ..super::degraded::window(
            vec![super::restarting::owner_actor(FAULTED) as usize],
            action,
        )
    });
    script.extend(window);
    let unavailable = crate::storage::store::sim::Arm::Unavailable;
    let record_read = (cell == Cell::RecordReadFails).then_some(unavailable);
    if let Some(arm) = cell.arm().or(record_read) {
        script.push(Episode {
            trigger: Trigger::When(acknowledged),
            scope: vec![FAULTED],
            action: Action::RestartArm(arm),
            heal: None,
        });
    }
    // A failed record read ends its incarnation `Rerun::Records`, and the fleet runs the next one as the process's
    // supervisor does, so the outage cell has no scripted return. A restart that ends `Exit::Held`, at a bump with no
    // acknowledged reply in the unknown-reply cells or at the coverage fencing's unknown write after the dropped bump
    // in the lost-write cell, runs again only when a stalled device clears: in those cells the host crashes at the
    // heal and returns one round later. When the unknown bump committed, its boot runs the held restart's next
    // incarnation; in the other two cells the standby has taken the shard over inside the window, and the boot runs
    // no restart of it. A failed step-1 record read ends its incarnation `Rerun::Records` as a failed role read does.
    match cell {
        Cell::Unknown { .. } | Cell::LostWrite => {
            script.push(down(FAULTED, Trigger::When(restart_healed), 1))
        }
        Cell::Outage | Cell::Latency | Cell::StaleCurrentRead | Cell::RecordReadFails => {}
    }
    script
}

/// H5, the standby of [`TAKEN`]'s shard, whose takeover a takeover cell faults.
pub(crate) const TAKER: usize = 5;
/// The cell of the shard H5 takes over from H0 in a takeover cell: s2, H0's third shard, whose shard number is 3.
pub(crate) const TAKEN: usize = 2;

fn takeover_script(cell: super::restarting::Takeover) -> Vec<Episode> {
    use super::restarting::Takeover;
    let acknowledged = |fleet: &Fleet<'_>| fleet.cells.iter().all(|cell| cell.acknowledged);
    let mut script = vec![Episode {
        trigger: Trigger::When(acknowledged),
        scope: vec![0],
        action: Action::Crash,
        heal: None,
    }];
    let actor = super::restarting::owner_actor(TAKER) as usize;
    let window = |action| Episode {
        trigger: Trigger::After(Pattern::TakeOver, 2),
        heal: Some(cell.rounds()),
        ..super::degraded::window(vec![actor], action)
    };
    script.push(match (cell, cell.window()) {
        (Takeover::Unknown { commit }, _) => Episode {
            trigger: Trigger::When(acknowledged),
            scope: vec![TAKER],
            action: Action::RestartArm(crate::storage::store::sim::Arm::Timeout { commit }),
            heal: None,
        },
        (_, action) => window(action.expect("a window cell")),
    });
    script
}

fn restart_healed(fleet: &Fleet<'_>) -> bool {
    use super::restarting::DOWN_ROUNDS;
    let returned = fleet.degraded.restarts.boots.first();
    let healed = returned.map(|round| round - DOWN_ROUNDS + super::degraded::FAULT_ROUNDS);
    healed.is_some_and(|healed| fleet.round - fleet.host_start >= healed)
}

pub(super) fn acknowledged_on_h0(fleet: &Fleet<'_>) -> bool {
    let mut owned = fleet
        .cells
        .iter()
        .filter(|cell| cell.holder == 0)
        .peekable();
    owned.peek().is_some() && owned.all(|cell| cell.acknowledged)
}

/// The detector bounds of every fleet agent at the fleet's time scale, with the agent's own self-suspicion threshold.
pub(crate) fn watch_bounds() -> WatchBounds {
    WatchBounds {
        detect: DetectBounds {
            h: H,
            d: 3,
            tau: 0,
            jitter: H / 2,
            peer_grace: 2 * H,
            exit_windows: 2,
            dwell: 3 * H,
            hosts: DETECT_HOSTS,
        },
        arbiter: ArbiterBounds {
            h: H,
            holder_grace: H / 2,
            k: 2,
            rounds: 3,
            clock_age: 100 * H,
            dwell: 2 * H,
            hosts: 8,
        },
        shards: 32,
        per_tick: 4,
        self_suspect: crate::host::agent::SELF_SUSPECT,
        sync: None,
    }
}

pub(super) fn host_key(host: Host) -> [u8; 32] {
    let mut key = [0x5A; 32];
    key[..8].copy_from_slice(&host.get().to_le_bytes());
    key
}

type Outgoing = (Vec<(Host, Vec<u8>)>, Vec<(Host, [u8; probe::LEN])>);

fn count_u32(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Up {
    Running,
    Paused,
    Down,
}

pub(crate) struct HostActor {
    pub(crate) member: usize,
    pub(crate) host: Host,
    pub(crate) up: Up,
    /// The round of the host's latest crash, or of the hosts' start for a host that never crashed. While the host is
    /// down, [`Fleet::end_due`] counts the loss bound from it.
    pub(super) stopped: u64,
    pub(crate) boot: u8,
    pub(crate) agent: Option<Agent>,
    /// The shard records of the host's zone as the host last read them.
    pub(super) records: Vec<ShardRecord>,
    /// Whether the next turn passes the host's records and the zone's placement to the agent's sync.
    resync: bool,
    unread: bool,
    /// The heartbeats carried to the host, each with the round its agent reads it in.
    pub(super) inbox: Vec<(u64, Vec<u8>)>,
    probes: Vec<(u64, [u8; probe::LEN])>,
    /// The volume a case watches at the host's agents, and none outside such a case.
    pub(super) watch: Option<VolumeId>,
    /// Each status of the watched volume that a turn of the host's agents received, with the round since the
    /// hosts started, in the order the agents received them: the fleet reads them from the slice it hands the
    /// agent's turn ([`Fleet::agent_turn`]). A boot of the host keeps it.
    pub(super) watched: Vec<(u64, LinkStatus)>,
    pub(super) held_volumes: Vec<(u32, VolumeId)>,
    /// The round since the hosts started and the recovery gauge of the last report the fleet accepted from the
    /// host's present boot ([`Fleet::sealed_headroom`]). `None` from a boot until the fleet accepts that boot's
    /// first report.
    pub(super) slot: Option<(u64, Gauge)>,
    pub(super) log: MemLog,
}

impl HostActor {
    fn nonce(&self) -> [u8; 16] {
        let mut nonce = [0xB0; 16];
        nonce[0] = self.member as u8 + 1;
        nonce[1] = self.boot;
        nonce
    }
}

/// `LeftOut` counts the GETs that the watches exclude because a pause of the shard's host permits a refusal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LeftOut {
    pub(crate) drawn: u32,
    pub(crate) taken: u32,
    pub(crate) beside: u32,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct HostLog {
    /// The nominations the agents' detectors published, read from each detector's publication count.
    pub(crate) nominations: u32,
    /// Each agent turn whose detector published nominations, as the round since the hosts started, the episodes'
    /// firings the fault script had logged by then (`Faults::firings`) and the count it published; the counts sum
    /// to [`HostLog::nominations`].
    pub(crate) published: Vec<(u64, usize, u32)>,
    /// The nomination witnesses the agents addressed to standby processes, re-sends of a kept nomination included.
    pub(crate) addressed: u32,
    /// Each witness of [`HostLog::addressed`] in send order: the round since the hosts started, the host whose agent
    /// addressed it to a standby process of its own, the witness's shard and the target it names, the `(g, owner, E)`
    /// of the shard record the nomination was made on.
    pub(crate) addressed_witnesses: Vec<(u64, u64, u32, crate::failover::retire::Target)>,
    pub(crate) vetoes: u32,
    /// Probe requests that one prober answered ALIVE and another DEAD, counted as the probers sent the replies.
    pub(crate) contested: u32,
    pub(crate) repair_demands: u32,
    pub(crate) host_losses: u32,
    pub(crate) lapsed: u32,
    /// Periods that took a lapsed witness and still started a takeover, issued a device command or wrote the shard
    /// record; [`LAPSED_ACTED`] fails on any.
    pub(crate) lapsed_acted: u32,
    /// Takeover loads that started while another takeover load of the same member was in progress, so the round
    /// loop stepped both loads of that host in the same rounds.
    pub(crate) overlapped: u32,
    /// Each recovery sweep of a tenure's retained objects (`Fleet::recovered`) once the hosts started, in sweep order:
    /// the tenure's shard, the round since the hosts started in which the sweep sent its first GET and the round in
    /// which its last GET had its outcome. The host loop runs no other process while a sweep drains its GETs.
    pub(crate) sweeps: Vec<(u32, u64, u64)>,
    /// The reruns that found no free tenure slot on their host and ran no incarnation, and the due fresh activations
    /// that waited for one. The rerun of an ended tenure ([`Fleet::rerun`]) and of an ended restart, takeover,
    /// standby view period or park ([`Fleet::rerun_refused`]) is counted once and leaves its queue. A held process's
    /// rerun ([`Fleet::rerun_refused`]) stays queued and is counted once in each round it finds no slot, and a due
    /// fresh activation once in every pass of the host loop it waits. [`UNSLOTTED`] fails on any.
    pub(crate) unslotted: u32,
    /// The reruns that ran no incarnation: a serving tenure's rerun whose host crashed while it was queued, one whose
    /// shard record named another owner or another tenure of its host when its turn came, whose cell served a
    /// tenure, or whose host was down, and the
    /// rerun of an ended restart, takeover, standby wait or park whose host had stopped, already served the cell or
    /// had the cell's restart queued as its return, whose host crashed while it was queued, or whose process started
    /// another incarnation first. A paused host's rerun stays queued until the host resumes. A replacement's first
    /// activation drops each rerun queued for its cell and counts it.
    pub(crate) rerun_dropped: u32,
    /// The reruns still queued when the run ended: each a paused host's, whose processes run nothing until it
    /// resumes.
    pub(crate) rerun_pending: u32,
    /// The queued reruns that a later ended tenure of the same cell replaced before their turn; any fails the run
    /// ([`RERUN_DISPLACED`]).
    pub(crate) rerun_displaced: u32,
    /// The next incarnations the host loop ran for a restart, takeover, held process, standby wait or park whose
    /// incarnation ended with an exit naming a rerun (`host::Exit::Rerun`, or a failed role read), each a role read
    /// and `host::recover`.
    pub(crate) refused_reruns: u32,
    pub(crate) rerun_shards: Vec<u32>,
    /// The agent turns after which the observer's detector read a peer `Dead` with a failure that needs a second
    /// observer class (`Failure::Gray`), the evidence the arbiter declines with `GrayNeedsSecondClass` when every
    /// vote comes from one class.
    pub(crate) gray_readings: u32,
    /// Each observer host and the peer it read `Dead` with a gray failure, once a pair.
    pub(crate) gray: std::collections::BTreeSet<(u64, u64)>,
    pub(crate) takeovers: Vec<Attempt>,
    /// For a `Stale` takeover refusal, `stale_refusals` stores `(round, standby host, shard)` when
    /// `acked.writes()` is zero and `stopped.commands` is empty.
    pub(crate) stale_refusals: Vec<(u64, u64, u32)>,
    pub(crate) reports: u32,
    /// The inputs a host's own agent or the report reader refused: a heartbeat, a probe message, a record sync or a
    /// watch tick the agent refused, a seal its writer refused and a sealed report the reader refused. A heartbeat
    /// refused `Sender` that authenticates under the key of a placed peer the receiver tracks no row for stays out,
    /// and so does a probe message that `stale_replies` or `unmatched_probes` counts.
    pub(crate) refused: u32,
    /// Probe replies a detector refused as stale.
    pub(crate) stale_replies: u32,
    /// Probe messages an agent refused as unmatched: a reply that matches no outstanding request to its sender
    /// (`Unrequested`) and a request whose suspect the receiver's detector tracks no row for (`Untracked`).
    pub(crate) unmatched_probes: u32,
    /// Each loss's drawn GETs as round offset, shard and object, in draw order.
    pub(crate) arrivals: Vec<(u64, u32, u8)>,
    /// The shards in their drawn boot order, and the round each episode fired at.
    pub(crate) boot: Vec<u32>,
    pub(crate) fired: Vec<Option<u64>>,
    pub(crate) exempt: BTreeSet<u32>,
    pub(crate) loads_beside_service: u32,
    /// GETs that a shard of a loading host served its object's bytes while that host's takeover load ran.
    pub(crate) served_beside_load: u32,
    pub(crate) twin_started: u32,
    /// Each deposed tenure's shard and the rounds from its host's resume to its withdrawal.
    pub(crate) withdrawals: Vec<(u32, u64)>,
    /// Deposed tenures still serving when the run ended.
    pub(crate) unwithdrawn: u32,
    /// View periods of [`Fleet::standby_waits`] and witness-bearing periods of [`Fleet::take_over`] that ended
    /// `Exit::Stopped`, whose role read named the host standby and that published no status at that read's target
    /// (STANDBY-PUBLISHES in `host::stand_by`). [`Fleet::publish_read`] counts them, and no other period.
    pub(crate) unpublished_waits: u32,
    /// Reports that reached their zone loop with an altered tag ([`Action::ForgeReport`]), counted as each is put
    /// before the loop, ahead of the tick that reads it.
    pub(crate) forged: u32,
    /// GETs of an object an acknowledged INVALIDATE covered that a later tenure served its bytes.
    pub(crate) stale_hits: u32,
    /// Each change of a host's accepted sealed report in a volume entry's store watermark and counted unknown store
    /// results, a host's first entry of each shard included.
    pub(crate) stores: Vec<SealedStore>,
    /// Each change of a host's accepted report in its attachments, workers and recovery gauges: the round since the
    /// hosts started, the host and the three gauges, the host's first accepted report included.
    pub(crate) headrooms: Vec<(u64, u64, [Gauge; 3])>,
    /// For each hold, the first report the fleet accepted during the hold, in acceptance order ([`HeldSlot`]).
    pub(crate) held_slots: Vec<HeldSlot>,
    /// Each start of a host's held entry: the round since the hosts started, the host and the shard, at each accepted
    /// report of the host's boot that carries the shard's entry in phase `Held` when the boot's previous accepted
    /// report did not, the boot's first accepted report included.
    pub(crate) held: Vec<(u64, u64, u32)>,
    /// The recovery each entry of [`HostLog::held`] carried in that report, at the same index: its kind, outcome,
    /// refusing check, next step and the class of the store error that check carries, as the report reader accepted
    /// them.
    pub(crate) held_recovery: Vec<HeldRecovery>,
    pub(crate) handoffs: Vec<super::handoff::Handed>,
    pub(crate) parks: Vec<super::handoff::Park>,
    /// Each status a parked restart published while its park stood: the round since the hosts started, the host and
    /// the shard. The list holds a parked restart's statuses.
    pub(crate) parked_published: Vec<(u64, u64, u32)>,
    /// Each standby wait that read its host named owner, ended `Rerun::RoleChanged` and queued its process's next
    /// incarnation: the round since the hosts started, the shard and the host. A wait of a process whose next
    /// incarnation was already queued is not listed.
    pub(crate) role_changes: Vec<(u64, u32, u64)>,
    /// Each view period of the waits that found two waiting processes on one shard, the running standby the record
    /// names and a process whose host the record names owner while another member holds the cell: the tick steps
    /// the standby's wait alone and ends the other's with no role read. Each entry holds the round since the hosts
    /// started, the shard, the host the record names owner and the standby's host. The `Debug` form leaves the list
    /// out, so no report line and no digest reads it. The list is meant to stay out: the host run's digest test holds
    /// a report that lists a dropped target to the run's digest, and a report's equality, which a replay is compared
    /// by, covers the list.
    pub(crate) dropped_targets: Vec<(u64, u32, u64, u64)>,
    /// `held_volume[i]` identifies the volume of `held[i]`.
    pub(crate) held_volume: Vec<VolumeId>,
    pub(crate) left_out: LeftOut,
}

/// The derived form less [`HostLog::dropped_targets`]: no report line and no digest reads that list, and a
/// report's equality, which a replay is compared by, covers it. A report's hash line reads the report's `Debug`
/// form, so a field printed here is part of every run's digest, and the host run's digest test edits each printed
/// field in turn: a field this impl stops printing fails its case there.
impl core::fmt::Debug for HostLog {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Self {
            nominations,
            published,
            addressed,
            addressed_witnesses,
            vetoes,
            contested,
            repair_demands,
            host_losses,
            lapsed,
            lapsed_acted,
            overlapped,
            sweeps,
            unslotted,
            rerun_dropped,
            rerun_pending,
            rerun_displaced,
            refused_reruns,
            rerun_shards,
            gray_readings,
            gray,
            takeovers,
            reports,
            refused,
            stale_replies,
            unmatched_probes,
            arrivals,
            boot,
            fired,
            exempt,
            loads_beside_service,
            served_beside_load,
            twin_started,
            withdrawals,
            unwithdrawn,
            unpublished_waits,
            forged,
            stale_hits,
            stores,
            headrooms,
            held_slots,
            held,
            held_recovery,
            handoffs,
            parks,
            parked_published,
            role_changes,
            dropped_targets: _,
            stale_refusals,
            held_volume,
            left_out,
        } = self;
        f.debug_struct("HostLog")
            .field("nominations", nominations)
            .field("published", published)
            .field("addressed", addressed)
            .field("addressed_witnesses", addressed_witnesses)
            .field("vetoes", vetoes)
            .field("contested", contested)
            .field("repair_demands", repair_demands)
            .field("host_losses", host_losses)
            .field("lapsed", lapsed)
            .field("lapsed_acted", lapsed_acted)
            .field("overlapped", overlapped)
            .field("sweeps", sweeps)
            .field("unslotted", unslotted)
            .field("rerun_dropped", rerun_dropped)
            .field("rerun_pending", rerun_pending)
            .field("rerun_displaced", rerun_displaced)
            .field("refused_reruns", refused_reruns)
            .field("rerun_shards", rerun_shards)
            .field("gray_readings", gray_readings)
            .field("gray", gray)
            .field("takeovers", takeovers)
            .field("stale_refusals", stale_refusals)
            .field("reports", reports)
            .field("refused", refused)
            .field("stale_replies", stale_replies)
            .field("unmatched_probes", unmatched_probes)
            .field("arrivals", arrivals)
            .field("boot", boot)
            .field("fired", fired)
            .field("exempt", exempt)
            .field("loads_beside_service", loads_beside_service)
            .field("served_beside_load", served_beside_load)
            .field("twin_started", twin_started)
            .field("withdrawals", withdrawals)
            .field("unwithdrawn", unwithdrawn)
            .field("unpublished_waits", unpublished_waits)
            .field("forged", forged)
            .field("stale_hits", stale_hits)
            .field("stores", stores)
            .field("headrooms", headrooms)
            .field("held_slots", held_slots)
            .field("held", held)
            .field("held_recovery", held_recovery)
            .field("held_volume", held_volume)
            .field("handoffs", handoffs)
            .field("parks", parks)
            .field("parked_published", parked_published)
            .field("role_changes", role_changes)
            .field("left_out", left_out)
            .finish()
    }
}

/// The recovery of one entry of [`HostLog::held`]: its kind, outcome, refusing check and next step, and the class of
/// the store error the refusing check carries. A restart's bump refuses with the same kind, outcome, check and next
/// step for every store error, so the class alone tells an unknown reply from any other refusal of the write.
pub(crate) type HeldRecovery = (
    Option<report::RecoveryKind>,
    Option<report::RecoveryOutcome>,
    Option<report::RecoveryCheck>,
    Option<report::RecoveryNext>,
    Option<report::StoreClass>,
);

/// One entry of [`HostLog::stores`]: the round since the hosts started, the host, the shard, and the entry's store
/// watermark and counted unknown store results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SealedStore {
    pub(crate) round: u64,
    pub(crate) host: u64,
    pub(crate) shard: u32,
    pub(crate) watermark: report::Watermark,
    pub(crate) unknown: Option<u64>,
}

/// One entry of [`HostLog::held_slots`]: the first report the fleet accepted from a holding host's boot at or after
/// the round a hold began ([`Fleet::held`]), with the hold still standing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HeldSlot {
    /// The round since the hosts started in which the hold began.
    pub(crate) since: u64,
    pub(crate) host: u64,
    pub(crate) shard: u32,
    /// The round since the hosts started in which the fleet accepted the report.
    pub(crate) round: u64,
    /// The report's recovery gauge.
    pub(crate) gauge: Gauge,
    /// Whether the hold was the host's only recovery at the report: the host held one cell and loaded none.
    pub(crate) alone: bool,
}

impl HostLog {
    /// `host`'s entries of [`HostLog::headrooms`] in order: the attachments, workers and recovery gauges of its
    /// first accepted report and of each later one that changed them.
    pub(crate) fn sealed(&self, host: u64) -> Vec<[Gauge; 3]> {
        (self.headrooms.iter())
            .filter(|(_, of, _)| *of == host)
            .map(|(_, _, gauges)| *gauges)
            .collect()
    }

    /// `host`'s entries of [`HostLog::stores`] for `shard`, in order.
    pub(crate) fn sealed_stores(
        &self,
        host: u64,
        shard: u32,
    ) -> impl Iterator<Item = &SealedStore> + Clone {
        (self.stores.iter()).filter(move |store| store.host == host && store.shard == shard)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Attempt {
    pub(crate) shard: u32,
    pub(crate) host: u64,
    /// The blocker a refused takeover names (`owners::blocker`: its refusal class's check, or its exit), or
    /// `Stopped` while the record names another owner, for a period that started no takeover or whose takeover
    /// refused with its compare-and-swap uncommitted and no device command issued; `None` once the takeover, or the
    /// next incarnation its refusal ended in, acquired a tenure. A takeover whose next incarnation refused too keeps
    /// its first refusal, whether or not its compare-and-swap committed; each record's version history holds every
    /// committed owner change.
    pub(crate) refused: Option<String>,
    /// The reservation commands the volume's table logged during the period, in order (`owners::commands_since`).
    pub(crate) commands: Vec<&'static str>,
    /// The round since the hosts started in which the fleet logged the attempt, as its period ended.
    pub(crate) round: u64,
    /// The episodes' firings the fault script had logged when the fleet logged the attempt (`Faults::firings`): a
    /// firing at a lower index read the takeover counts before the attempt.
    pub(crate) firings: usize,
    /// What the period was given and what it read and wrote, `None` for a row no period of the fleet wrote.
    pub(crate) consumed: Option<Consumed>,
}

/// What a standby period took from its inbox and did with the shard record. [`Fleet::take_over`] writes it where
/// the period runs, from the witness and the receive time the period was given and from the period's own store
/// client, and never from [`HostLog::addressed_witnesses`]: a witness of a takeover or of a refusal reads the
/// period's own row and holds the list of addresses against it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Consumed {
    /// The nomination the period took, as the send it answers: the round since the hosts started in which the
    /// host's agent addressed it, the host addressed, the shard and the target.
    pub(crate) nomination: (u64, u64, u32, crate::failover::retire::Target),
    /// The shard record the period's role read returned to its client, `None` where the read returned no value that
    /// decodes as the cell's shard record.
    pub(crate) read: Option<ShardRecord>,
    /// The record the period's last write of the shard record carried, with whether the store acknowledged it as
    /// committed; `None` for a period that issued no write of the shard record.
    pub(crate) wrote: Option<(ShardRecord, bool)>,
}

pub(crate) const TAKEOVERS: &str = "witness takeovers missing";
pub(crate) const DUTY_RERUN: &str =
    "a store result with an unknown outcome ended the tenure's duties or reran its incarnation";
pub(crate) const ACK_BEFORE_COMMIT: &str =
    "a tenure acknowledged an INVALIDATE without a committed coverage write of its own";
pub(crate) const DUTY_FAULT: &str = "witness duty-store-fault missing";
pub(crate) const DUTY_EXIT: &str =
    "a tenure's serving duties ended at an exit its scenario does not script";
pub(crate) const DUTY_ACKNOWLEDGED: &str = "witness duty-acknowledged missing";
pub(crate) const UNKNOWN_REPORTED: &str = "witness unknown-store-result-reported missing";
pub(crate) const REGRESSION_WITHDRAWN: &str = "witness regression-withdrawn missing";
pub(crate) const REGRESSION_REPORTED: &str = "witness regression-alarm-reported missing";
pub(crate) const NAMESPACE_REPORTED: &str = "witness namespace-alarm-reported missing";
pub(crate) const NAMESPACE_RERAN: &str = "witness namespace-rerun missing";
pub(crate) const REGRESSION_RERAN: &str = "witness regression-rerun missing";
pub(crate) const WAIT_UNMODELED: &str =
    "a standby period ended at an exit the fleet does not model";
pub(crate) const WAIT_EXIT: &str =
    "a standby's wait with no witness ended at a rerun exit its scenario does not script";
pub(crate) const TORN_KEPT: &str =
    "a torn-down owner kept its custody past the teardown's patience";
pub(crate) const UNSLOTTED: &str = "a rerun found no free tenure slot on its host";
pub(crate) const RERUN_DISPLACED: &str = "a queued rerun was replaced before its turn";
/// The standby-publication rule: each view period of [`Fleet::standby_waits`] or witness-bearing period of
/// [`Fleet::take_over`] that ends `Exit::Stopped` and whose role read names the host standby publishes that read's
/// status.
pub(crate) const WAIT_UNPUBLISHED: &str = "a standby period whose role read named its host standby published no status at that read's target";
pub(crate) const TAKEOVER_HOSTS: &str = "witness takeover-hosts missing";
pub(crate) const TWO_LOADS: &str = "witness two-loads-on-one-host missing";
pub(crate) const BESIDE_SERVICE: &str = "witness load-while-serving-own-shard missing";
pub(crate) const HOST_LOSSES: &str = "witness host-losses missing";
pub(crate) const HELD_UNKNOWN: &str = "witness held-at-unknown-bump missing";
/// The forged-report witness: an altered report reached its zone loop ([`HostLog::forged`]) and a sealed status of
/// the run counts a report refused for its tag (`alarms::refused_tags`).
pub(crate) const FORGED: &str = "witness forged-report missing";
pub(crate) const RECONCILER_READ: &str = "witness reconciler-aimed-read missing";
pub(crate) const LOOP_WITHDRAWN: &str = "witness loop-withdrawn-and-restarted missing";
/// The instance the zone double lists attached in [`Scenario::ForeignAttach`], which no fleet host runs.
pub(crate) const FOREIGN_INSTANCE: &str = "i-0f0f0f0f0f0f0f0f0";
/// The member whose report [`Scenario::Forged`] alters on its way to the zone loop: H2.
pub(crate) const FORGED_MEMBER: usize = 2;
/// The host of H3, whose restart of s3 holds at its unknown bump in [`Scenario::UnknownBump`].
pub(crate) const UNKNOWN_HOST: u64 = 1004;
/// The host of H0, s3's named standby, which takes the held s3 over in [`Scenario::UnknownBump`].
pub(crate) const UNKNOWN_STANDBY: u64 = 1001;
pub(crate) const PARTITION_LOST: &str = "witness partition-lost missing";
pub(crate) const REPAIR_DEMAND: &str = "witness repair-demand missing";
pub(crate) const VETO: &str = "witness veto missing";
pub(crate) const UNNAMED_SUCCESSOR: &str =
    "a lost shard recovered on a host other than its named standby";
pub(crate) const SUSPECT_TAKEOVER: &str =
    "an observer that a veto or its self-suspicion bars nominated or took a shard over";
pub(crate) const UNWITHDRAWN: &str = "a deposed owner kept serving to the end of the run";
pub(crate) const STALE_HIT: &str =
    "a later tenure served an object an acknowledged INVALIDATE covered";
pub(crate) const CHECKPOINT: &str = "a shard record dropped or replaced its named checkpoint";
pub(crate) const WITHDRAWN: &str = "witness withdrawn missing";
pub(crate) const REFUSED_INPUT: &str =
    "a detector, a report writer or the report reader refused a host's own input";
pub(crate) const OVER_ATTACHED: &str = "a volume record holds more live attaches than MAX_ATTACHED";
pub(crate) const UNRECORDED_ATTACH: &str =
    "an attach request preceded its attach record or a detach preceded its pair's drop";
pub(crate) const UNISSUED_CREATE: &str = "a create request preceded its receipt's issue write";
pub(crate) const REWRITE: &str = "a reconciler's census write committed the census it found";
pub(crate) const STANDBY_LOSS_TAKEOVER: &str = "a shard whose owner survived was taken over";
pub(crate) const PROBER_PREMISE: &str = "premise prober-quorum missing";
pub(crate) const FULL_CENSUS: &str = "witness census-lists-every-shard missing";
pub(crate) const REENROLLED: &str = "witness reenrolled missing";
pub(crate) const UNHELD_REFUSED: &str = "witness takeovers-refused-with-no-holder missing";
pub(crate) const UNHELD_PARKED: &str = "witness restarts-parked-with-no-holder missing";
pub(crate) const UNHELD_UNNAMED: &str = "witness shards-unserved-with-no-blocker missing";
pub(crate) const REPLACED: &str = "witness standby-replaced missing";
pub(crate) const FRESH_HOSTS: &str = "witness fresh-hosts missing";
pub(crate) const QUORUM_UNREACHABLE: &str = "witness quorum-unreachable missing";
pub(crate) const SELF_SUSPECT: &str = "witness self-suspect-blockers missing";
pub(crate) const FIVE_DESIGNATIONS: &str = "witness five-designations missing";
pub(crate) const AT_CAP: &str = "witness census-at-cap missing";
pub(crate) const REFUSED_FULL: &str = "witness refused-full missing";
pub(crate) const PAST_TARGET: &str = "witness standby-past-target missing";
pub(crate) const REDESIGNATED: &str = "witness redesignated-attached-host missing";
pub(crate) const DEPOSED_NAMED: &str = "witness deposed-owner-named-standby missing";
pub(crate) const ATTACH_CLOSED: &str = "witness attach-reclaimed missing";
pub(crate) const RETIREMENT: &str = "witness retirement-requested missing";
pub(crate) const SPARE_SERVED: &str = "witness spare-fresh-start missing";
pub(crate) const FLIP_ACROSS: &str = "witness flip-across-standby-write missing";
pub(crate) const RECORD_REFUSED: &str = "witness standby-record-refused missing";
pub(crate) const DISPLACED_WITNESS: &str =
    "a standby's attach record returned its witness on a volume a flip displaced";
pub(crate) const CONDITION: &str = "witness census-write-refused-condition missing";
pub(crate) const STALE_DESIGNATION: &str = "witness stale-designation-refused missing";
pub(crate) const CRASH_CELL: &str = "witness crash-cell missing";
pub(crate) const VOLUME_STALLED: &str = "witness volume-stalled missing";
pub(crate) const STALLED_TAKEOVER: &str = "witness takeovers-of-stalled-shard missing";
pub(crate) const NO_TAKEOVER: &str = "witness stall-with-no-takeover missing";
/// The serve-first branch behind a hold: the stalled shard's record kept its owner, and each nominated period of
/// its standby was refused `Stale` with no write and no reservation command.
pub(crate) const STALE_NOMINATIONS: &str = "witness nominations-refused-stale missing";
/// Behind the takeover fence's mark, one takeover committed on the record the held restart's successor bumped.
pub(crate) const CURRENT_TAKEOVER: &str = "witness takeover-on-bumped-record missing";
/// The takeover fence ended the bring-up of the takeover branch's successor, the successor admitted nothing, and the
/// taker swept the same volume's whole retained set.
pub(crate) const SUPERSEDED_UNSERVED: &str = "witness superseded-successor-unserved missing";
pub(crate) const IMPAIRED: &str = "witness volume-impaired-blocker missing";
pub(crate) const DEVICE_HOLD: &str = "witness device-failure-hold missing";
pub(crate) const RESTART_AFTER_STALL: &str = "witness restart-after-stall missing";
pub(crate) const WARM_AFTER_STALL: &str = "witness warm-after-stall missing";
pub(crate) const VOLUME_LOST: &str = "witness volume-lost missing";
pub(crate) const FLIPS: &str = "witness flips missing";
pub(crate) const COLD_START: &str = "witness cold-start missing";
pub(crate) const HOLD_LATCHED: &str = "witness hold-latched missing";
pub(crate) const LATCHED_AT_CREATE: &str = "witness hold-latched-at-create missing";
pub(crate) const HOLD_RELEASED: &str = "witness hold-released missing";
pub(crate) const MOVED_TWICE: &str = "a shard on a stalled volume changed hands more than once";
pub(crate) const HEALTHY_MOVED: &str = "a shard whose volume is healthy changed hands";
pub(crate) const WAIT_DEVICE: &str = "a standby wait held a device";
pub(crate) const LAPSED_ACTED: &str =
    "a standby's period acted on a witness that had lapsed when the period took it";
/// The name of a host loop's horizon stall that [`Fleet::unsent`] attributes to a standby's wait.
pub(crate) const RESEND: &str =
    "a kept nomination was not sent again while its target stayed in the records";
/// The rounds without a witness after which [`Fleet::unsent`] names a waiting standby. The agents' window is one
/// round, and in the host-loss case with a store timeout on a takeover the agents address the waiting standby a
/// witness in four rounds of five, so the longest gap between two witnesses there is two rounds.
pub(crate) const RESEND_WINDOWS: u64 = 16;
pub(crate) const SECOND_VOLUME: &str = "a replacement receipt's create made a second volume";
pub(crate) const UNPROVIDED: &str =
    "a replacement receipt records a volume the provider did not make for its token";
pub(crate) const CREATE_BEFORE_RELEASE: &str =
    "a create reached the provider before the operator released the correlated hold";
pub(crate) const STRANDED: &str =
    "a volume no shard record names stayed active with no crash after its flip";
pub(crate) const DISPLACED_STRANDED: &str = "witness displaced-volume-stranded missing";
pub(crate) const AZ_DOWN: &str = "witness az-down missing";
pub(crate) const AZ_RESTARTS: &str = "witness az-restarts missing";
pub(crate) const FENCE_CHECKED: &str = "witness fence-before-admission checked missing";
pub(crate) const AZ_IMPAIRED: &str = "witness az-volumes-retained missing";
pub(crate) const AZ_DEPOSED: &str = "witness az-deposed missing";
pub(crate) const AZ_ACKNOWLEDGED: &str = "witness az-acknowledged missing";
pub(crate) const DOWN_ZONE_WRITE: &str = "a zone with every host stopped took a shard-record or receipt commit, a volume-record commit other than one non-role entry's end, or a create, attach or detach request";
pub(crate) const OTHER_ZONE: &str =
    "a zone loss changed another zone's shard record, volume record, census or tenure";
pub(crate) const DEPOSED_SERVED: &str = "a deposed host served after its zone returned";
pub(crate) const NO_BUMP: &str = "a returning owner restarted without an attempt bump";
pub(crate) const RESTART_TWICE: &str = "a zone log holds one returning restart twice";
pub(crate) const UNROWED: &str = "a zone restart, a lost or a stalled volume or a stall window names a shard that holds no shard row";
pub(crate) const COLD_RETURN: &str = "a returning owner did not serve its retained set warm";
pub(crate) const HANDED_OFF: &str = "witness handoff-committed missing";
pub(crate) const TARGET_SERVED: &str = "witness target-lineage-served missing";
pub(crate) const TARGET_PARKED: &str = "witness target-parked missing";
pub(crate) const FRESH_DESIGNATED: &str = "witness fresh-host-designated missing";
pub(crate) const DESIGNATED_RECOVERED: &str = "witness designated-host-recovered missing";
pub(crate) const PARKED_DEVICE: &str =
    "a restart that refused its ended attach issued a reservation command";
pub(crate) const PARKED_PERIOD: &str =
    "a parked process issued a reservation command in a view period";
pub(crate) const PARKED_STATUS: &str = "a parked process published a status";
pub(crate) const UNHELD_SILENT: &str =
    "a restart parked for want of a holder published no parked status";

/// The outcomes every zone scenario requires of its [`ZoneLog`](super::zones::ZoneLog): each commit the down zone
/// takes during the outage ends one non-role entry of a volume record or is the loop's release of an ended entry it
/// detached before the outage (counted apart as `down_releases`), and its provider calls and its create, attach and
/// detach requests stay at their counts; every other zone keeps its records, censuses and tenures; each
/// returning owner's tenure is one attempt above the shard record its restart read, by a bump the shard's history
/// holds ([`bump_of`]), and served its whole retained set ([`owes_a_retained_set`]); and each restart of a host
/// whose record named another owner is refused. The host
/// checks of [`expected`] stand ahead of these outcomes, the checkpoint rule among them, so a control that judges
/// a zone outcome on a record those checks refuse calls this function.
pub(crate) fn zone_outcome(report: &super::Report) -> Option<super::Verdict> {
    use super::Verdict;
    let zones = &report.zones;
    if zones.down_writes > 0 || zones.down_calls > 0 || zones.down_requests != [0; 3] {
        let at = format!(
            "{} writes, {} provider calls, {:?} requests",
            zones.down_writes, zones.down_calls, zones.down_requests
        );
        return Some(Verdict::Fail(DOWN_ZONE_WRITE, at));
    }
    if !zones.other_moved.is_empty() || !zones.other_censuses.is_empty() {
        let at = format!(
            "shards {:?} censuses {:?}",
            zones.other_moved, zones.other_censuses
        );
        return Some(Verdict::Fail(OTHER_ZONE, at));
    }
    let mut restarted = BTreeSet::new();
    for &(shard, host, tenure, from) in &zones.restarts {
        let rows = report.shards.iter();
        let named = |row: &super::ShardReport| row.placement.shard.get() == shard;
        let Some(row) = rows.into_iter().position(named) else {
            let at = format!("a zone restart of shard {shard} host {host}");
            return Some(Verdict::Fail(UNROWED, at));
        };
        if !restarted.insert((shard, host, tenure.g, tenure.a)) {
            let at = format!("shard {shard} host {host}");
            return Some(Verdict::Fail(RESTART_TWICE, at));
        }
        let recoveries = &report.shards[row].recoveries;
        let at = recoveries.iter().rposition(|r| r.tenure == tenure);
        let at = at.filter(|&at| recoveries[at].host.get() == host && recoveries[at].after_crash);
        let bump = bump_of(report, shard, tenure).filter(|bump| bump.owner.get() == host);
        let (Some(at), Some(bump)) = (at, bump) else {
            return Some(Verdict::Fail(NO_BUMP, format!("shard {shard} host {host}")));
        };
        if tenure.a != (u64::from(from) + 1) * 2 {
            return Some(Verdict::Fail(NO_BUMP, format!("shard {shard} host {host}")));
        }
        let swept = recoveries[at].sweep;
        let owed = owes_a_retained_set(report, shard, bump);
        if swept.is_none_or(|(eligible, served)| served != eligible || (eligible == 0 && owed)) {
            return Some(Verdict::Fail(
                COLD_RETURN,
                format!("shard {shard} swept {swept:?}"),
            ));
        }
        if history_at(report, row).is_none() {
            let at = format!("shard {shard} holds no single history");
            return Some(Verdict::Fail(COLD_RETURN, at));
        }
    }
    let served = zones.deposed.iter();
    if let Some((shard, host, ..)) = served
        .into_iter()
        .find(|(.., check, _)| check == super::zones::RESTARTED)
    {
        return Some(Verdict::Fail(
            DEPOSED_SERVED,
            format!("shard {shard} host {host}"),
        ));
    }
    None
}

/// `bump_of` returns the shard record committed by the bump that started `tenure`.
fn bump_of(report: &super::Report, shard: u32, tenure: Tenure) -> Option<&ShardRecord> {
    let versions = versions_of(report, shard);
    bump_at(versions, tenure).map(|at| &versions[at])
}

/// `bump_at` recognizes the start of `tenure` only when its first matching record equals
/// [`crate::failover::flip::bumped`] applied to the preceding record.
fn bump_at(versions: &[ShardRecord], tenure: Tenure) -> Option<usize> {
    let named = |version: &ShardRecord| {
        super::owners::tenure_at(crate::failover::retire::Target::of(version)) == tenure
    };
    let at = versions.iter().position(named)?;
    let ahead = versions.get(at.checked_sub(1)?)?;
    (crate::failover::flip::bumped(ahead).ok()? == versions[at]).then_some(at)
}

/// Whether a returning owner of `shard` owes a nonempty retained set: `bump`, the version of the shard record
/// its restart's bump committed ([`bump_of`]), names a checkpoint that holds an entry, so the restart built a warm
/// source from it (`WarmSource::new`) and the tenure loaded that entry warm. A named checkpoint of no entry, as
/// the one a replacement's first tenure publishes before it caches an object, owes an empty set: the tenure loads
/// warm and an empty sweep is its whole retained set. A record that names no checkpoint, as on a replacement
/// volume no tenure has published a checkpoint on, gives the restart no warm source: its tenure attaches cold and
/// retains nothing, and an empty sweep is its whole retained set. The entry count is the one the shard's history
/// recorded with the checkpoint's capture, where that capture landed ahead of the Publish that names it
/// ([`captured_by`]). A tenure whose named checkpoint the history recorded no such capture of owes a nonempty set.
fn owes_a_retained_set(report: &super::Report, shard: u32, bump: &ShardRecord) -> bool {
    let entries = |named| captured_by(report, shard, named);
    (bump.checkpoint).is_some_and(|named| entries(named).is_none_or(|entries| entries > 0))
}

/// The row of shard `shard`: the row at the shard's number among the report's shard rows, which a listed report
/// (`oracles::listed`) holds one a shard from shard 1 on. None for a shard number the report holds no row at: one
/// above the rows of a report cut to fewer shards, and shard 0. The witnesses of [`outcome`] are built ahead of the
/// dependency-fault judgment, so one that reads a shard's row reads it here and stays unreached without it.
pub(crate) fn row_of(report: &super::Report, shard: u32) -> Option<&super::ShardReport> {
    report.shards.get((shard as usize).checked_sub(1)?)
}

/// The committed versions of shard `shard`'s record, from the history row that names the shard and not from the
/// row's place among the rows; none for a shard the report holds no history row of, which each reader then judges
/// as a record that holds no version.
fn versions_of(report: &super::Report, shard: u32) -> &[ShardRecord] {
    let rows = report.evidence.histories.iter();
    let row = rows.into_iter().find(|(of, _)| of.get() == shard);
    row.map_or(&[][..], |(_, versions)| &versions[..])
}

/// The capture rows of shard `shard`: the row at the shard's number among `Evidence::captures`. The rows carry no
/// shard number; the report builds one a cell in the cells' order, as it builds `Report::shards`, and the place of
/// the shard's history row among the history rows decides nothing here. None for a shard number the report holds
/// no capture row at.
fn captures_of(
    report: &super::Report,
    shard: u32,
) -> &[(records::NamedCheckpoint, usize, Option<u64>)] {
    let at = (shard as usize).checked_sub(1);
    let row = at.and_then(|at| report.evidence.captures.get(at));
    row.map_or(&[][..], |row| &row[..])
}

/// The entry count of the capture of `named` that shard `shard`'s history recorded, where the capture stands ahead
/// of the Publish that names it: the capture's row equals `named` whole, by slot, session, capture and units, and
/// the store version its last unit landed at (`Evidence::captures`) lies below the store version of the record's
/// first version that names `named`, which is the write that published it. The two are read from two sources: the
/// landing from the World's samples of the media beside the record's version at each serving turn, the Publish
/// from the versions the store double kept. A tenure writes and reads back every unit of a capture before it
/// submits the Publish, so a run whose record names a checkpoint in the turn its last unit landed, or before it,
/// reads no capture of it here. None too for a checkpoint of no capture row, for a row that holds no landing, for
/// a checkpoint that no version with a store version names, and for a shard the report holds no history row of.
fn captured_by(
    report: &super::Report,
    shard: u32,
    named: records::NamedCheckpoint,
) -> Option<usize> {
    let captures = captures_of(report, shard);
    let &(_, entries, landed) = captures.iter().find(|(of, ..)| *of == named)?;
    let (versions, stored) = paired(report, shard)?;
    let mut stored = versions.iter().zip(stored.iter().copied());
    let (_, published) = stored.find(|(version, _)| version.checkpoint == Some(named))?;
    (landed? < published).then_some(entries)
}

/// Each store version corresponds to the shard record at the same index. Exactly one history row and one version
/// row must name the shard, and each history record must hold the shard's id. The history and version rows must
/// have equal lengths, and store versions must count up by one from the store's first version. Any violation
/// yields `None`.
pub(super) fn paired(report: &super::Report, shard: u32) -> Option<(&[ShardRecord], &[u64])> {
    let mut histories = (report.evidence.histories.iter()).filter(|(of, _)| of.get() == shard);
    let (Some((id, versions)), None) = (histories.next(), histories.next()) else {
        return None;
    };
    if versions.iter().any(|record| record.shard != *id) {
        return None;
    }
    let stored = stored_versions(report, *id, versions.len())?;
    Some((&versions[..], stored))
}

pub(crate) const HISTORY_ROWS: &str =
    "a shard's record history is not one filed row that its store versions number";

pub(crate) fn unpaired(report: &super::Report) -> Option<super::Verdict> {
    let ids = report.shards.iter().map(|row| row.placement.shard.get());
    let refused = ids
        .into_iter()
        .find(|&shard| paired(report, shard).is_none())?;
    Some(super::Verdict::Fail(
        HISTORY_ROWS,
        format!("shard {refused}"),
    ))
}

/// The returning tenures the fence-before-admission check judged: those with a logged first admission.
fn fence_checked(report: &super::Report) -> usize {
    let admitted = |shard: u32, tenure: Tenure| {
        let admissions = report.evidence.admissions.iter();
        admissions
            .into_iter()
            .any(|of| of.shard.get() == shard && of.tenure == tenure)
    };
    let returned = report.zones.restarts.iter();
    returned
        .filter(|&&(shard, _, tenure, _)| admitted(shard, tenure))
        .count()
}

pub(crate) const PROVISIONED: &str = "a host loss made a create call on the provider double";

/// Whether a reconciler run with no volume lost by the injector called the zone doubles' provider: LOSS-NEEDS-EVIDENCE
/// read on the provider double itself, beside fleet oracle F2's reading of the records and receipts.
fn config_provisions(report: &super::Report) -> bool {
    report.config.scenario.repairs() && report.volumes.lost.is_empty() && report.volumes.calls > 0
}

pub(crate) const CONTENDED: &str = "witness second-reconciler-after-loss missing";
pub(crate) const SLOT_MOVED: &str = "witness slot-moved-inside-designation missing";
pub(crate) const FIXPOINT: &str = "a settled zone's loop made a store write or a mutating call";
pub(crate) const FIXPOINT_TICKS: &str = "witness ticks-after-settle missing";
pub(crate) const SILENT_MOVED: &str =
    "a census slot or a shard record of a silent host whose instance runs changed";
pub(crate) const SILENT_WINDOW: &str = "witness silent-past-the-window missing";
/// In [`Scenario::HeldRing`], H0 holds shard 1 and H3 holds shard 4.
pub(crate) const RING: [(u32, u64); 2] = [(1, 1001), (4, 1004)];
/// Each shard in [`RING`] must have a successful takeover by a different host at or before round 200.
pub(crate) const RING_ROUNDS: u64 = 200;
pub(crate) const RING_MOVED: &str = "witness held-ring-taken-over missing";
pub(crate) const KEPT_NEIGHBOURS: &str = "witness kept-neighbours-of-a-stalled-volume missing";
pub(crate) const WAVE_RESTARTS: &str = "witness wave-restarts missing";
pub(crate) const WAVE_ADMISSIONS: &str = "witness wave-admissions-in-every-zone missing";
pub(crate) const SERIAL_RESTARTS: &str = "witness serial-restarts-on-one-host missing";
pub(crate) const COLOR_ADVANCED: &str = "witness color-advanced missing";
pub(crate) const PARTNER_IN_FLIGHT: &str = "witness partner-in-flight missing";
pub(crate) const WAVE_HELD_UNPROTECTED: &str = "witness wave-held-by-an-unprotected-shard missing";
pub(crate) const WAVE_HALTED_REFUSED: &str = "witness wave-halted-by-a-refused-restart missing";
pub(crate) const WAVE_RETRIED: &str = "witness wave-canary-retried missing";
pub(crate) const WAVE_DONE: &str = "witness wave-done-in-every-zone missing";
pub(crate) const HANDOFF_ADMITTED: &str = "witness planned-handoff-stopped-on-its-transfer missing";
pub(crate) const HANDOFF_TARGET_SERVED: &str = "witness planned-handoff-target-served missing";
pub(crate) const HANDOFF_NEIGHBOUR_GETS: &str =
    "witness requests-on-neighbours-during-handoff missing";
pub(crate) const HANDOFF_VERIFIED: &str = "witness planned-handoff-verified missing";
pub(crate) const SEALED_RECORDS: &str = "witness sealed-reports-and-statuses missing";
pub(crate) const FAULT_MET: &str = "witness handoff-fault-met missing";
pub(crate) const HANDOFF_RESUMED: &str = "witness handoff-resumed missing";
pub(crate) const REQUEST_REFUSED: &str = "witness handoff-request-refused missing";
pub(crate) const RESTART_AFTER_WITHDRAWAL: &str = "witness restart-after-withdrawal missing";
pub(crate) const OUTGOING_CRASHED: &str = "witness outgoing-process-crashed missing";
pub(crate) const TARGET_DIED: &str = "witness handoff-target-died missing";
pub(crate) const OUTGOING_LOST: &str = "witness outgoing-host-lost-after-its-restart missing";
pub(crate) const TAKEOVER_UNREAD: &str = "witness target-takeover-unread-by-the-loop missing";
pub(crate) const HIT_DURING_OUTAGE: &str = "witness hit-during-store-outage missing";
pub(crate) const LATENCY_ACK: &str = "witness latency-deferred-ack missing";
pub(crate) const UNKNOWN_COMMIT: &str = "witness unknown-page-commit missing";
pub(crate) const FIRST_OWNER_REQUEST: &str = "witness first-owner-request missing";
pub(crate) const UNKNOWN_REREAD: &str = "witness unknown-page-reread missing";
pub(crate) const HELD_MISSED: &str = "witness held-object-missed missing";
pub(crate) const HIT_DURING_FAULT: &str = "witness hit-during-store-fault missing";
pub(crate) const HELD_PAGE_STOPPED: &str = "witness held-page-write-stopped missing";
pub(crate) const RESTART_REFUSED: &str = "witness restart-refused-in-store-fault missing";
pub(crate) const RESTART_DEFERRED: &str = "witness restart-deferred missing";
pub(crate) const RESTART_REBUMPED: &str = "witness rebumped-after-unknown missing";
pub(crate) const RESTART_AFTER_HEAL: &str = "witness restart-after-heal missing";
pub(crate) const FIRST_RESTART_REQUEST: &str = "witness first-restart-request missing";
pub(crate) const RESTART_REGRESSED: &str = "witness restart-regressed missing";
pub(crate) const RESTART_SUPERSEDED: &str = "witness standby-takeover-after-held-restart missing";
pub(crate) const TAKEOVER_REFUSED: &str = "witness takeover-refused-in-store-outage missing";
pub(crate) const TAKEOVER_AFTER_HEAL: &str = "witness takeover-after-heal missing";
pub(crate) const TAKEOVER_DEFERRED: &str = "witness takeover-deferred missing";
pub(crate) const UNKNOWN_TAKEOVER_CAS: &str = "witness unknown-takeover-cas missing";
pub(crate) const TAKEOVER_LINEAGE: &str = "witness lineage-restart-after-unknown-cas missing";
pub(crate) const TAKEOVER_STANDBY: &str = "witness standby-wait-after-lost-cas missing";
pub(crate) const FIRST_TAKEOVER_REQUEST: &str = "witness first-takeover-request missing";
pub(crate) const DEPOSED_OFFERED: &str = "witness deposed-offered missing";
pub(crate) const RESERVATION_CONFLICT: &str = "witness reservation-conflict missing";
pub(crate) const RETURN_BEFORE_COMMIT: &str = "witness return-before-commit missing";
pub(crate) const RETURN_AFTER_COMMIT: &str = "witness return-after-commit missing";
pub(crate) const STOPPED_BEFORE_PREEMPT: &str = "witness successor-stopped-before-preempt missing";
pub(crate) const STOPPED_AFTER_PREEMPT: &str = "witness successor-stopped-after-preempt missing";
pub(crate) const THIRD_HOST: &str = "witness third-host missing";
pub(crate) const CYCLE_ROUNDS: &str = "witness drawn-rounds-fired missing";
pub(crate) const CYCLE_BOUNDARIES: &str = "witness every-boundary-sampled missing";
pub(crate) const CYCLE_UNREAD: &str = "witness boundary-tables-read missing";
pub(crate) const CYCLE_UNTOUCHED: &str = "witness untouched-shard-requests missing";
pub(crate) const LEFTOVER_ENDS: &str = "witness leftover-entries-ended missing";
pub(crate) const SERVED_ENDS: &str = "witness ends-behind-the-return missing";
pub(crate) const LEFTOVER_DROPS: &str = "witness leftover-pairs-dropped missing";
pub(crate) const LEFTOVER_DETACHES: &str = "witness leftover-instances-detached missing";
pub(crate) const FENCED_ENDS: &str = "witness paused-owner-attaches-fenced missing";
pub(crate) const CYCLE_WORK: &str = "witness background-workload missing";
pub(crate) const CYCLE_WINDOWS: &str = "witness census-reached-by-crash-windows missing";
pub(crate) const CYCLE_ERRORS: &str = "witness device-errors-delivered missing";
pub(crate) const CYCLE_LOSSES: &str = "witness volume-losses-released missing";
pub(crate) const RERUN_AFTER_REFUSED_READ: &str = "witness rerun-after-refused-read missing";
pub(crate) const RETAKEN_AFTER_NOMINATION: &str =
    "witness retaken-after-repeated-nomination missing";
pub(crate) const DEPOSED_FENCED: &str = "witness deposed-fenced missing";
pub(crate) const RERUN_AFTER_REFUSED_RECORDS: &str = "witness rerun-after-refused-records missing";
pub(crate) const CHECKPOINT_DROPPED: &str = "witness checkpoint-dropped missing";
pub(crate) const COLD_REOPENED: &str = "witness cold-reopened missing";
pub(crate) const SUFFIX_RESTORED: &str = "witness suffix-restored missing";
pub(crate) const COLD_PUBLISHED: &str = "witness cold-published missing";

/// The first exit a tenure's serving duties named that its scenario does not script, as a failed verdict. A
/// deposition's exit is scripted on the evidence of the duties turn that named it ([`super::ExitRecords`]): a
/// `Deposed` whose shard record then named a later tenure, and a `Rerun(RecordedHolder)` whose shard reservation
/// another pair then held, the successor's preempt, while the record at the tenure's close names a later tenure. So
/// are
/// `Rerun(Withdrawn)` of a regression or store-instance scenario's faulted boot tenure of [`DUTY_CELL`], the `Retire` of s0's
/// tenure when the foreign registrant's Report or the foreign attachment's listing triggers its retirement, and `Stopped` of the outgoing tenure whose
/// planned handoff committed and whose `serve::ended` named `Stopped`. In a scenario whose duties take planned
/// requests, `Rerun(Planned)` is scripted for the tenure that took a request the sink handed for it, and `Stopped`
/// for the tenure an admitted transfer stopped. In every scenario `Rerun(Planned)` is scripted for a tenure whose
/// duties read their roll due when it closed ([`super::ExitRecords::roll_due`]), whose publications the shard's
/// record showed in every checkpoint slot of the layout in the turn that named the exit ([`filled_its_slots`]) and
/// whose record named a standby under the tenure's own attempt, beside the checkpoint it named in that turn
/// ([`named_a_standby`]): the bound roll of duties built with a capture policy and a roll cap, by the cause and the
/// start condition the record holds beside the duties' own reading. An exit that no duties turn named is no
/// roll's. A legal bound roll the record does not show is not scripted and fails the
/// rule: a stage refused for placement, a suffix at its handoff bound, and a capture start with no free slot
/// where a slot is quarantined and no committed version names it, as after a stage abandoned past a unit write
/// or a Publish whose store error a later Confirm settled as not committed. Any other exit of a shard's last
/// tenure fails, whatever the tenure's authority reads.
pub(crate) fn unscripted_exit(report: &super::Report) -> Option<super::Verdict> {
    use crate::failover::serving::{Cause, Deposing};
    let regressed = matches!(
        report.config.scenario,
        Scenario::PageRegressed | Scenario::RecordRegressed | Scenario::RecordNamespace
    );
    let faulted = report.duties.faulted.as_ref().map(|faulted| faulted.tenure);
    let withdrawn = crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn);
    let shard = DUTY_SHARD;
    let (at, tenure, exit, _) =
        report
            .duties
            .exits
            .iter()
            .find(|(at, tenure, exit, records)| {
                let regression =
                    regressed && *at == shard && Some(*tenure) == faulted && *exit == withdrawn;
                let foreign = matches!(
                    report.config.scenario,
                    Scenario::Foreign | Scenario::ForeignAttach
                ) && *at == 1
                    && matches!(exit, crate::host::Exit::Retire(_));
                let transferred = *exit == crate::host::Exit::Stopped
                    && (report.waves.transfers.iter()).any(|transfer| {
                        transfer.shard == *at
                            && transfer
                                .stopped
                                .is_some_and(|(_, stopped)| stopped == *tenure)
                    });
                let requested = *exit == crate::host::Exit::Rerun(crate::host::Rerun::Planned)
                    && (report.waves.handed.iter()).any(|handed| {
                        handed.taken && (handed.shard, handed.tenure) == (*at, *tenure)
                    });
                let planned = report.config.scenario.plans() && (requested || transferred);
                let rolled = *exit == crate::host::Exit::Rerun(crate::host::Rerun::Planned)
                    && records.roll_due
                    && records.version.is_some_and(|met| {
                        filled_its_slots(report, *at, *tenure, met)
                            && named_a_standby(report, *at, *tenure, met)
                    });
                let handed = *exit == crate::host::Exit::Stopped
                    && (report.hosts.handoffs.iter()).any(|handed| {
                        handed.shard == *at
                            && handed.tenure == *tenure
                            && handed.committed
                            && handed.exit == Some(crate::host::Exit::Stopped)
                    });
                let holder = crate::host::Exit::Rerun(crate::host::Rerun::RecordedHolder);
                // A withdrawal is the fence's by two roads. A lapsed deferral: the exit's turn read the lapse
                // verified and its duties named no exit, so no store error of that turn ended it. A Reservation
                // Conflict: the turn read the fence's mark behind the ended entry, the entry a preempt may take.
                let lapse = records.withdrawal == Some(Cause::Unverified) && records.lapse_verified;
                let conflict = records.withdrawal == Some(Cause::Status(Deposing::Conflict));
                let left = *exit == withdrawn;
                let own = (tenure.g, tenure.a);
                let names = |version: &ShardRecord| {
                    (version.generation.get(), u64::from(version.attempts) * 2) == own
                };
                // When a withdrawn turn reports a conflict and `records.named` names a later tenure, `fenced`
                // requires the shard version immediately before `met` to name `own`.
                let succeeded = left && conflict && records.named.is_some_and(|named| named > own);
                let fenced = (*exit == holder || (left && (lapse || conflict)))
                    && (records.named == Some(own) || succeeded)
                    && (records.version.zip(records.fenced)).is_some_and(|(met, look)| {
                        let (versions, stored) = paired(report, *at).unwrap_or_default();
                        let read = stored.iter().position(|&version| version == met);
                        let read = read.and_then(|read| match succeeded {
                            true => versions
                                .get(read.checked_sub(1)?)
                                .filter(|&before| names(before)),
                            false => versions.get(read),
                        });
                        read.is_some_and(|read| {
                            let look = (read.active, look);
                            let read = std::slice::from_ref(read);
                            if left && conflict {
                                super::oracles::marked_at(&report.evidence, read, *tenure, look)
                            } else {
                                super::oracles::ended_at(&report.evidence, read, *tenure, look)
                            }
                        })
                    });
                let scripted = regression || foreign || planned || handed || rolled || fenced;
                // A write after the exit's turn, such as a later takeover of the shard or the same host's rerun,
                // excuses nothing: the successor stands in the records the duties met.
                let superseded = match exit {
                    crate::host::Exit::Deposed => records.named.is_some_and(|named| own < named),
                    crate::host::Exit::Rerun(crate::host::Rerun::RecordedHolder) => {
                        records.named.is_some() && records.held_by_other && own < records.closed
                    }
                    _ => false,
                };
                !superseded && !scripted
            })?;
    let at = format!("shard {at} tenure {tenure:?} exit {exit:?}");
    Some(super::Verdict::Fail(DUTY_EXIT, at))
}

/// Whether the record of shard `at` showed, in the turn that named `tenure`'s exit, that the tenure's publications
/// filled the layout's checkpoint slots: the versions the store had committed by `met`, the record's store version
/// in that turn, name checkpoints of the tenure's session, each one whose capture the shard's history recorded
/// whole, landed ahead of the Publish that names it ([`captured_by`]), in every slot of the layout. A tenure
/// writes each slot at most once, so its next capture start finds no free slot and its roll is due. A version
/// committed after that turn shows nothing of the exit's cause, and a named checkpoint of no such capture fills
/// no slot.
fn filled_its_slots(report: &super::Report, at: u32, tenure: Tenure, met: u64) -> bool {
    let session = super::degraded::fence_of(tenure);
    let written: BTreeSet<u32> = versions_by(report, at, met)
        .filter_map(|version| version.checkpoint)
        .filter(|named| named.session == session)
        .filter(|named| captured_by(report, at, *named).is_some())
        .map(|named| named.slot)
        .filter(|&slot| slot < crate::storage::warm_sim::layout().slots)
        .collect();
    written.len() >= crate::storage::warm_sim::layout().slots as usize
}

/// Whether the record of shard `at` named a standby under `tenure`'s own attempt, beside the checkpoint the roll
/// started from, in a version the store had committed by `met`, the record's store version in the turn that named
/// the tenure's exit. The duties start a bound roll only from one view of the record that names a standby and the
/// checkpoint their own read names (`Duties::roll_starts`). A tenure whose slots are filled publishes no further
/// checkpoint, so that checkpoint is the one the record named in the exit's turn, and a standby counts only in a
/// version that names it. A standby named under another tenure, beside an earlier checkpoint or behind the
/// exit's turn shows nothing of the roll's start.
fn named_a_standby(report: &super::Report, at: u32, tenure: Tenure, met: u64) -> bool {
    let own = |version: &ShardRecord| {
        (version.generation.get(), u64::from(version.attempts) * 2) == (tenure.g, tenure.a)
    };
    let started = versions_by(report, at, met).last();
    let started = started.map(|version| version.checkpoint);
    versions_by(report, at, met).any(|version| {
        own(version) && version.standby.is_some() && Some(version.checkpoint) == started
    })
}

/// The versions of shard `at`'s record that the store had committed by the store version `met`, each paired with
/// its store version through the row of `Evidence::shard_versions` that names the shard ([`paired`]).
fn versions_by(report: &super::Report, at: u32, met: u64) -> impl Iterator<Item = &ShardRecord> {
    let (versions, stored) = paired(report, at).unwrap_or_default();
    (versions.iter().zip(stored.iter().copied()))
        .filter(move |&(_, version)| version <= met)
        .map(|(version, _)| version)
}

/// The first rerun exit of a standby's view period with no witness that the run's scenario does not script, as a failed
/// verdict: a `Rerun(Records)` or a `Rerun(RoleChanged)` among a shard's `wait_exits`. A wait's role read ends its
/// period `Rerun(Records)` only on a withdrawn store client, which a regression, another store instance or a failed
/// watermark log leaves, and no host scenario brings one to a standby's wait, so no scenario scripts that exit.
/// `Rerun(RoleChanged)` is scripted for the target of a handoff whose transfer committed: the handoff's row names the
/// shard and the waiting host its target at or before the period's round, the logs hold the transfer's commit, and the
/// shard's record history holds that transfer, a version that names the waiting host owner directly after one that
/// names the handoff's outgoing host, another host, owner. A handoff of the host log (`HostLog::handoffs`) committed
/// when its row names the attempt counter of the record its transfer committed (`Handed::attempts`), and the history's
/// version naming the target holds that counter. A transfer of the wave log that the sink handed
/// (`WaveLog::transfers`) committed when the fleet ended the tenure it stopped (`Transfer::stopped`), which the fleet
/// does once the record names the target, or when the store took the transfer write that a fault cell's fault met
/// (`WaveLog::answered`); a fault cell arms its fault for the one transfer its run hands. A takeover by the waiting
/// host leaves such a pair of versions too, so the pair scripts nothing without the row of a handoff that committed:
/// a handoff whose transfer committed nothing scripts no exit, whatever takeover follows it.
pub(crate) fn unscripted_wait(report: &super::Report) -> Option<super::Verdict> {
    use crate::host::{Exit, Rerun};
    // Each handoff whose transfer committed: its shard, outgoing host and target, the round it scripts from, and
    // the attempt counter a host-log row's transfer committed.
    let handoffs = (report.hosts.handoffs.iter()).filter_map(|handed| {
        let committed = Some(handed.attempts?);
        let at = Some(handed.round);
        Some((handed.shard, handed.from, handed.to, at, committed))
    });
    let wrote = (report.waves.answered.iter())
        .any(|answered| answered.step == super::handoff_faults::Step::Transfer && answered.wrote);
    let transfers = (report.waves.transfers.iter())
        .filter(|transfer| transfer.stopped.is_some() || wrote)
        .map(|transfer| {
            (
                transfer.shard,
                transfer.from,
                transfer.to,
                transfer.handed,
                None,
            )
        });
    let handed: Vec<_> = handoffs.chain(transfers).collect();
    for (at, shard) in report.shards.iter().enumerate() {
        let of = shard.placement.shard.get();
        let history = history_at(report, at);
        let transferred = |from: u64, to: u64, committed: Option<u32>| {
            let moved = |pair: &[ShardRecord]| {
                pair[0].owner.get() == from
                    && pair[1].owner.get() == to
                    && committed.is_none_or(|attempts| pair[1].attempts == attempts)
            };
            from != to && history.is_some_and(|versions| versions.windows(2).any(moved))
        };
        let scripted = |wait: &super::owners::WaitExit| match wait.exit {
            Exit::Rerun(Rerun::Records) => false,
            Exit::Rerun(Rerun::RoleChanged | Rerun::RoleUnsettled) => {
                handed.iter().any(|&(shard, from, to, at, committed)| {
                    shard == of
                        && to == wait.host
                        && at.is_some_and(|at| at <= wait.round)
                        && transferred(from, wait.host, committed)
                })
            }
            // Every other exit is the waiting-phase rule's or the unmodeled-exit rule's.
            _ => true,
        };
        if let Some(wait) = shard.wait_exits.iter().find(|wait| !scripted(wait)) {
            let at = format!(
                "shard {of} host {} round {} exit {:?}",
                wait.host, wait.round, wait.exit
            );
            return Some(super::Verdict::Fail(WAIT_EXIT, at));
        }
    }
    None
}

/// The first shard whose record dropped or replaced its named checkpoint, as a failed verdict ([`CHECKPOINT`]).
///
/// A tenure under a capture policy names each checkpoint it publishes, so a version of a shard whose duties hold
/// one may name a checkpoint the shard's history recorded a capture of, whole by its slot, session, capture and
/// units, where that capture landed ahead of the Publish that names it ([`captured_by`]), of a session that a
/// tenure of the shard activated, at or before the tenure the version itself names. Each pair of versions that
/// `drop_of` recognizes, in any generation's run, is an admitted clear, and the shard's recorded drops number the
/// admitted clears of each of its history rows. A history row admits a clear when [`paired`] returns store
/// versions for that row. The rule fails a shard if two history rows that name it hold different records, if a
/// history row that names it holds records of two shard ids, or if a
/// version that names a checkpoint immediately precedes a lower-generation version. From an
/// admitted clear on,
/// each version of that generation has an
/// empty checkpoint field or a published checkpoint later, in (session, capture) order, than the checkpoint the
/// latest admitted clear at or before that version cleared. A
/// shard listed in `DutyLog::plain` names the seeded checkpoint until an admitted drop clears it, and names that
/// checkpoint alone. Each
/// version that names another checkpoint than the version before it names a later one, by session and then by
/// capture: none returns to an earlier checkpoint, the seed's included, and none changes a checkpoint's slot or
/// units under one session and capture. Such a version names a checkpoint of the session of the tenure the
/// version itself names: a tenure publishes under its own session, and a version another tenure commits keeps the
/// checkpoint it read.
///
/// A flip writes the first version of a higher generation's run with an empty checkpoint field
/// (`failover::flip::flipped`), so a run that follows a lower generation fails when its first version names a
/// checkpoint. `drop_of` recognizes a pair only while every version ahead of the pair carries the pair's
/// generation or a lower one, so each admitted clear stands in a run of the highest generation the shard's
/// history has reached. After a generation decrease, the run's first version must name no checkpoint, retain
/// the checkpoint field of the last version of that generation's latest earlier run, or name a later published
/// checkpoint of its own tenure's session.
///
/// A history of a shard the report holds no row of reads no activation and no capture. Both are read by the
/// shard's number, not by the place of its history row. [`outcome`] judges this rule ahead of the zone outcomes;
/// `Report::credit` judges the duty-exit rule first, and a host run's credit needs both.
pub(crate) fn checkpoint_outcome(report: &super::Report) -> Option<super::Verdict> {
    let histories = &report.evidence.histories;
    for (shard, versions) in histories.iter() {
        let split = (histories.iter()).any(|(of, other)| of == shard && other != versions);
        let mixed = (versions.windows(2)).any(|pair| pair[0].shard != pair[1].shard);
        let activated = report.activated(*shard);
        let capturing = !report.duties.plain.contains(&shard.get());
        let own = |record: &ShardRecord| {
            (record.generation.get() << 32) | (u64::from(record.attempts) * 2)
        };
        let published = |record: &ShardRecord| {
            capturing
                && record.checkpoint.is_some_and(|named| {
                    let refused = (report.evidence.drops.iter()).any(|drop| {
                        drop.shard == *shard
                            && super::degraded::fence_of(drop.tenure) == named.session
                    });
                    named.session <= own(record)
                        && !refused
                        && (activated.iter())
                            .any(|(tenure, _)| super::degraded::fence_of(*tenure) == named.session)
                        && captured_by(report, shard.get(), named).is_some()
                })
        };
        let fell = versions.windows(2).any(|pair| {
            let (named, lower) = (&pair[0], &pair[1]);
            lower.generation < named.generation && named.checkpoint.is_some()
        });
        let runs: Vec<&[ShardRecord]> = versions
            .chunk_by(|a, b| a.generation == b.generation)
            .collect();
        let starts = runs.iter().scan(0, |next, run| {
            let start = *next;
            *next += run.len();
            Some(start)
        });
        let starts: Vec<usize> = starts.collect();
        let clears: Vec<usize> = (admitted_drops(report, *shard, versions))
            .map(|(clear, _)| clear)
            .collect();
        let changed = runs.iter().enumerate().any(|(at, run)| {
            let seed = &run[0];
            let flipped = at > 0 && runs[at - 1][0].generation < seed.generation;
            let kept = flipped && seed.checkpoint.is_some();
            let order = |record: &ShardRecord| {
                (record.checkpoint).map(|named| (named.session, named.capture))
            };
            let mut resumed = (0..at)
                .rev()
                .filter(|&of| runs[of][0].generation == seed.generation);
            let resumed = resumed.find_map(|of| runs[of].last());
            let rejoined = at > 0
                && !flipped
                && seed.checkpoint.is_some_and(|named| {
                    let retained = resumed.is_some_and(|last| last.checkpoint == seed.checkpoint);
                    let later = resumed.is_none_or(|last| order(last) < order(seed));
                    let tenured = named.session == own(seed);
                    !retained && !(published(seed) && tenured && later)
                });
            let cleared_by = |version: usize| {
                let of_generation = |&&clear: &&usize| {
                    clear <= starts[at] + version && versions[clear].generation == seed.generation
                };
                let clear = clears.iter().rev().find(of_generation);
                clear.map(|&clear| &versions[clear - 1])
            };
            let earlier = (run.windows(2).enumerate()).any(|(before, pair)| {
                !clears.contains(&(starts[at] + before + 1))
                    && pair[1].checkpoint != pair[0].checkpoint
                    && order(&pair[1]) <= order(&pair[0])
            });
            let unpublished =
                (run.iter().enumerate()).any(|(version, record)| match cleared_by(version) {
                    Some(_) if record.checkpoint.is_none() => false,
                    Some(cleared) => !published(record) || order(record) <= order(cleared),
                    None => record.checkpoint != seed.checkpoint && !published(record),
                });
            let foreign = (run.windows(2)).any(|pair| {
                pair[1].checkpoint != pair[0].checkpoint
                    && (pair[1].checkpoint).is_some_and(|named| named.session != own(&pair[1]))
            });
            kept || rejoined || unpublished || earlier || foreign
        });
        let receipts = report.evidence.drops.iter();
        let receipts = receipts.filter(|drop| drop.shard == *shard).count();
        let opened = report.evidence.opened.iter();
        let named = |row: &&super::Opened| {
            row.shard == *shard
                && (versions.iter()).any(|version| version.checkpoint == Some(row.named))
        };
        let unowed = opened.filter(named).any(|row| {
            let entries = |named| captured_by(report, shard.get(), named);
            let kept = entries(row.restored).zip(entries(row.named));
            let whole = kept.is_some_and(|(restored, own)| {
                own.checked_add(row.omitted as usize) == Some(restored)
            });
            row.omitted == 0 || !whole
        });
        if split || mixed || fell || changed || unowed || receipts != clears.len() {
            let at = format!("shard {}", shard.get());
            return Some(super::Verdict::Fail(CHECKPOINT, at));
        }
    }
    None
}

/// `carried` preserves the history position of each matching incarnation reply for `shard` across
/// `carry_publish`. The first pre-carry match determines the position.
pub(crate) fn carried(report: &mut super::Report, shard: u32, from: Tenure, to: Option<Tenure>) {
    let versions = |report: &super::Report| -> Vec<records::ShardRecord> {
        let histories = report.evidence.histories.iter();
        let own = histories.filter(|(of, _)| of.get() == shard);
        own.flat_map(|(_, versions)| versions.iter().copied())
            .collect()
    };
    let before = versions(report);
    carry_publish(report, shard, from, to);
    let after = versions(report);
    for of in &mut report.degraded.restarts.incarnations {
        let read =
            (of.replied).and_then(|reply| before.iter().position(|version| *version == reply));
        if let (true, Some(read)) = (of.shard == shard, read) {
            of.replied = Some(after[read]);
        }
    }
}

/// For `shard`, `carry_publish` matches `from`'s session across history, capture, and `Evidence::opened` records.
/// With `Some(to)`, each match names `to`'s session.
/// With `None`, each matched version inherits the latest earlier unmatched version's `checkpoint`, or `None` if none
/// exists. For `shard`, `carry_publish` removes matching capture entries and removes an `opened` row only when
/// `row.named.session` matches `from`'s session.
pub(crate) fn carry_publish(
    report: &mut super::Report,
    shard: u32,
    from: Tenure,
    to: Option<Tenure>,
) {
    let was = super::degraded::fence_of(from);
    let now = to.map(super::degraded::fence_of);
    let own = |named: &records::NamedCheckpoint| named.session == was;
    for (of, versions) in &mut report.evidence.histories {
        if of.get() != shard {
            continue;
        }
        let mut kept = None;
        for version in versions.iter_mut() {
            match (version.checkpoint, now) {
                (Some(mut named), Some(session)) if own(&named) => {
                    named.session = session;
                    version.checkpoint = Some(named);
                }
                (Some(named), None) if own(&named) => version.checkpoint = kept,
                (other, _) => kept = other,
            }
        }
    }
    let row = (shard as usize).checked_sub(1);
    if let Some(row) = row.and_then(|at| report.evidence.captures.get_mut(at)) {
        match now {
            Some(session) => {
                for (named, ..) in row.iter_mut().filter(|(named, ..)| own(named)) {
                    named.session = session;
                }
            }
            None => row.retain(|(named, ..)| !own(named)),
        }
    }
    let opened = &mut report.evidence.opened;
    match now {
        Some(session) => {
            for row in opened.iter_mut().filter(|row| row.shard.get() == shard) {
                for named in [&mut row.restored, &mut row.named] {
                    if own(named) {
                        named.session = session;
                    }
                }
            }
        }
        None => opened.retain(|row| !(row.shard.get() == shard && own(&row.named))),
    }
}

/// `publishers` returns tenures in history order for checkpoints that differ from the first version's checkpoint.
/// It collapses consecutive equal sessions in the filtered sequence.
pub(crate) fn publishers(report: &super::Report, shard: u32) -> Vec<Tenure> {
    let versions = versions_of(report, shard);
    let seeded = versions.first().and_then(|version| version.checkpoint);
    let mut sessions: Vec<u64> = (versions.iter())
        .filter_map(|version| version.checkpoint)
        .filter(|named| Some(*named) != seeded)
        .map(|named| named.session)
        .collect();
    sessions.dedup();
    sessions.into_iter().map(super::super::tenure_of).collect()
}

/// `renumber` gives shard `shard`'s row of `Evidence::shard_versions` one store version for each version of its
/// history. The sequence starts at the row's previous first value, or at `1` for an empty row.
pub(crate) fn renumber(report: &mut super::Report, shard: u32) {
    let versions = versions_of(report, shard).len();
    for (of, stored) in &mut report.evidence.shard_versions {
        if of.get() == shard {
            let first = stored.first().copied().unwrap_or(1);
            *stored = (first..).take(versions).collect();
        }
    }
}

/// The two witnesses of a retirement the operator served for [`FAULTED`]'s shard with the spare on `host`: the
/// request was served and the refused volume retired, and one tenure started the spare cold on `host`. The shard's
/// first recovery is on that host, under a tenure the activation log names there: the earlier volume serves no
/// tenure, so the first recovery is that of the first tenure that served the spare, the tenure the cold start counts
/// (`Fleet::risen`). The activation log alone names a bring-up that started, before its load.
fn spare_served(report: &super::Report, host: Option<Host>) -> Vec<(bool, &'static str)> {
    let volumes = &report.volumes;
    let shard = FAULTED as u32 + 1;
    let served = (volumes.served_retirements.iter())
        .any(|&(of, requests, retired)| of == shard && requests >= 1 && retired);
    let cold = volumes.cold.contains(&shard);
    let recovered = report.shards.get(FAULTED).is_some_and(|row| {
        (row.recoveries.first()).is_some_and(|r| {
            Some(r.host) == host
                && report
                    .activated(row.placement.shard)
                    .contains(&(r.tenure, r.host))
        })
    });
    vec![
        (served, RETIREMENT),
        (served && cold && recovered, SPARE_SERVED),
    ]
}

fn outcome(report: &super::Report) -> Result<Vec<(bool, &'static str)>, super::Verdict> {
    use super::Verdict;
    use crate::failover::zone_loop::actuate::Verdict as StepVerdict;
    // The rules and the witnesses below read a cell's row by its place in the report's shard rows. A report whose
    // rows are not its shape's shards is judged ahead of them, by the failure the dependency-fault judgment gives
    // it, and reaches none of them.
    if !super::oracles::listed(report)
        && let Some(failed) = super::oracles::degraded(report)
    {
        return Err(failed);
    }
    let log = &report.hosts;
    let taken: Vec<(u32, u64)> = (log.takeovers.iter())
        .filter(|attempt| attempt.refused.is_none())
        .map(|attempt| (attempt.shard, attempt.host))
        .collect();
    let hosts: BTreeSet<u64> = taken.iter().map(|(_, host)| *host).collect();
    let twice = (hosts.iter()).any(|host| taken.iter().filter(|(_, of)| of == host).count() >= 2);
    for (shard, versions) in &report.evidence.histories {
        // Inside one generation a takeover moves the shard to the standby its record names; a flip moves it to the
        // host of the spare its record names.
        let unnamed = versions.windows(2).find(|pair| {
            let named = if pair[0].generation == pair[1].generation {
                pair[0].standby
            } else if pair[1].reach != Reach::Shared {
                super::lost::attached_first(report, pair[1].active)
            } else {
                pair[0].spare.map(|(_, host)| host)
            };
            pair[0].owner != pair[1].owner && named != Some(pair[1].owner)
        });
        if let Some(pair) = unnamed {
            let at = format!("shard {} on host {}", shard.get(), pair[1].owner.get());
            return Err(Verdict::Fail(UNNAMED_SUCCESSOR, at));
        }
    }
    let evidence = &report.evidence;
    let cap = crate::failover::records::MAX_ATTACHED;
    // The histories are judged first: a run's report reads each shard's peak from them, so a failure of the cap
    // names the volume and store version of the first version over it. The shard's peak fails a report whose
    // `attached` alone is over the cap.
    if let Some((volume, version, live)) =
        super::oracles::over_attached(&evidence.volume_histories, cap)
    {
        let at = format!("volume {} version {version} holds {live}", volume.as_str());
        return Err(Verdict::Fail(OVER_ATTACHED, at));
    }
    if let Some((shard, attached)) =
        (evidence.attached.iter()).find(|(_, attached)| *attached > cap)
    {
        let at = format!("shard {} holds {attached}", shard.get());
        return Err(Verdict::Fail(OVER_ATTACHED, at));
    }
    let reads = evidence.pair_reads.iter();
    let unbound =
        reads.map(|read| super::oracles::pairs_committed(&evidence.volume_histories, read));
    if let Some(failed) = unbound.into_iter().find(|verdict| !verdict.passed()) {
        return Err(failed);
    }
    if report.recon.unordered > 0 {
        let breaks = &report.recon.breaks;
        if let Some(create) = breaks.iter().find(|of| of.starts_with("create of ")) {
            return Err(Verdict::Fail(UNISSUED_CREATE, create.clone()));
        }
        let at = format!("{} requests: {}", report.recon.unordered, breaks.join("; "));
        return Err(Verdict::Fail(UNRECORDED_ATTACH, at));
    }
    if config_provisions(report) {
        let at = format!("{} create calls", report.volumes.calls);
        return Err(Verdict::Fail(PROVISIONED, at));
    }
    if let Some((writes, calls)) = report.recon.breach.or(report.recon.after_settle)
        && writes + calls > 0
    {
        let at = format!("{writes} writes, {calls} calls");
        return Err(Verdict::Fail(FIXPOINT, at));
    }
    if report.recon.rewrites > 0 {
        return Err(Verdict::Fail(
            REWRITE,
            format!("{} writes", report.recon.rewrites),
        ));
    }
    if log.unpublished_waits > 0 {
        let at = format!("{} periods", log.unpublished_waits);
        return Err(Verdict::Fail(WAIT_UNPUBLISHED, at));
    }
    if log.unwithdrawn > 0 {
        return Err(Verdict::Fail(
            UNWITHDRAWN,
            format!("{} tenures", log.unwithdrawn),
        ));
    }
    if log.stale_hits > 0 {
        return Err(Verdict::Fail(STALE_HIT, format!("{} GETs", log.stale_hits)));
    }
    if let Some(failed) = checkpoint_outcome(report) {
        return Err(failed);
    }
    if let Some(orphan) = (report.evidence.drops.iter())
        .find(|drop| !(report.evidence.histories.iter()).any(|(shard, _)| *shard == drop.shard))
    {
        let at = format!("shard {}", orphan.shard.get());
        return Err(Verdict::Fail(CHECKPOINT, at));
    }
    if log.refused > 0 {
        return Err(Verdict::Fail(
            REFUSED_INPUT,
            format!("{} refused", log.refused),
        ));
    }
    let ended = crate::host::Exit::Refused(crate::host::Refusal::Restart(
        crate::failover::restart::Check::Local(crate::failover::restart::Local::Ended),
    ));
    // A restart that refused at its ended attach refused ahead of its device step; a restart that parked at
    // another exit may have refused after that step, so its own commands are not judged here.
    if let Some(park) =
        (log.parks.iter()).find(|park| park.exit == ended && !park.commands.is_empty())
    {
        let at = format!(
            "shard {} host {}: {:?}",
            park.shard, park.host, park.commands
        );
        return Err(Verdict::Fail(PARKED_DEVICE, at));
    }
    // A parked process holds no device, whichever exit parked it.
    if let Some(park) = (log.parks.iter()).find(|park| !park.in_periods.is_empty()) {
        let at = format!(
            "shard {} host {}: {:?}",
            park.shard, park.host, park.in_periods
        );
        return Err(Verdict::Fail(PARKED_PERIOD, at));
    }
    if let Some((round, host, shard)) = log.parked_published.first() {
        let at = format!("shard {shard} host {host} round {round}");
        return Err(Verdict::Fail(PARKED_STATUS, at));
    }
    let unheld = crate::host::Exit::Refused(crate::host::Refusal::Restart(
        crate::failover::restart::Check::Unheld,
    ));
    let silent = |park: &&super::handoff::Park| {
        park.exit == unheld && park.periods > 0 && park.published == 0
    };
    if let Some(park) = log.parks.iter().find(silent) {
        let at = format!("shard {} host {}", park.shard, park.host);
        return Err(Verdict::Fail(UNHELD_SILENT, at));
    }
    let config = report.config;
    let scenario = config.scenario;
    let silent = matches!(
        scenario,
        Scenario::FalseSuspicion | Scenario::PartitionLossAt
    );
    if silent && (!taken.is_empty() || log.nominations > 0) {
        let at = format!("{} nominations, {} takeovers", log.nominations, taken.len());
        return Err(Verdict::Fail(SUSPECT_TAKEOVER, at));
    }
    let recon = &report.recon;
    if let Some(faulted) = &report.duties.faulted {
        let shard = DUTY_SHARD;
        let ended = (report.duties.exits.iter())
            .any(|(at, tenure, ..)| *at == shard && *tenure == faulted.tenure);
        let unknown = matches!(scenario, Scenario::StoreUnknown(_));
        // An unknown-reply cell faults a write of the duty shard, so its report holds that shard's row. A report
        // cut below the row fails here, ahead of the witness that credits the fault.
        if unknown && report.shards.get(DUTY_CELL).is_none() {
            let at = format!("missing duty shard {shard}");
            return Err(Verdict::Fail(super::oracles::SHARD_ROWS, at));
        }
        if unknown && (ended || faulted.recoveries != 1) {
            let at = format!(
                "shard {shard} exits {:?} recoveries {}",
                report.duties.exits, faulted.recoveries
            );
            return Err(Verdict::Fail(DUTY_RERUN, at));
        }
        // Over a regressed coverage read the tenure acknowledges nothing; otherwise it acknowledges after a commit.
        let page_regressed = scenario == Scenario::PageRegressed;
        if let Some(acknowledged_at) = faulted.acknowledged_at
            && (acknowledged_at <= faulted.held_at || page_regressed)
        {
            let at = format!(
                "shard {shard} page commits {} at hold, {acknowledged_at} at ack",
                faulted.held_at
            );
            return Err(Verdict::Fail(ACK_BEFORE_COMMIT, at));
        }
    }
    if scenario == Scenario::PartitionRepairAt {
        let s2 = (recon.designations.iter()).find(|d| d.shard == 3 && d.after_loss);
        // `Fleet::turn` calls `host_round` before `reconcile_round`, so a nomination stamped with the designation's
        // round was published before the designation.
        let early = match (recon.first_nomination, s2) {
            (Some(nominated), Some(designated)) => nominated <= designated.round,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if early {
            let at = format!("first nomination at round {:?}", recon.first_nomination);
            return Err(Verdict::Fail(SUSPECT_TAKEOVER, at));
        }
    }
    let census_versions = report.evidence.censuses.len();
    let roles = |record: &ShardRecord| (record.owner, record.standby);
    let rowed = |shard: &crate::net::ownership::Shard| {
        (report.shards.iter()).any(|row| row.placement.shard == *shard)
    };
    // The rules that read each row's history count an evidence history of a shard that no row names as a shard
    // with no single history.
    let unrowed = (report.evidence.histories.iter()).find(|(shard, _)| !rowed(shard));
    let changed = (0..report.shards.len())
        .filter(|&at| {
            history_at(report, at).is_none_or(|versions| {
                (versions.windows(2)).any(|pair| roles(&pair[0]) != roles(&pair[1]))
            })
        })
        .count()
        + usize::from(unrowed.is_some());
    if config.scenario == Scenario::StandbySilent
        && (!recon.designations.is_empty() || census_versions > 1 || changed > 0)
    {
        let at = format!(
            "{} designations, {census_versions} census versions, {changed} shards with a changed owner or standby or with no single history",
            recon.designations.len()
        );
        return Err(Verdict::Fail(SILENT_MOVED, at));
    }
    // The step whose volume write committed across the flip returns no witness, so its row does not advance.
    if scenario == Scenario::StandbyAcrossFlip
        && let Some(across) = recon.across
        && across.verdict == Some(StepVerdict::Advance)
    {
        let at = format!(
            "shard {} host {} round {}",
            across.shard,
            across.host.get(),
            across.round
        );
        return Err(Verdict::Fail(DISPLACED_WITNESS, at));
    }
    let standby_only = match scenario {
        Scenario::StandbyLoss | Scenario::StandbySilent => true,
        Scenario::Crash(cell) => !cell.fresh,
        _ => false,
    };
    if standby_only && !taken.is_empty() {
        let at = format!("{} takeovers", taken.len());
        return Err(Verdict::Fail(STANDBY_LOSS_TAKEOVER, at));
    }
    let after_loss = |repair| {
        let designated = recon.designations.iter();
        designated
            .filter(|d| d.after_loss && d.repair == repair)
            .count()
    };
    let needed = after_loss(Repair::Need(Need::Standby)) + after_loss(Repair::Need(Need::Fresh));
    let fresh_taken: Vec<u32> = (taken.iter())
        .filter(|(shard, host)| {
            (recon.designations.iter()).any(|d| {
                d.shard == *shard && d.host == *host && d.repair == Repair::Need(Need::Fresh)
            })
        })
        .map(|(shard, _)| *shard)
        .collect();
    let fresh_hosts = fresh_taken.len();
    let blocked = |blocker| {
        (recon.blockers.iter())
            .filter(|(_, _, b, _)| *b == blocker)
            .count()
    };
    let census = report.evidence.census_entries;
    let volumes = &report.volumes;
    let moved = |shard: u32| {
        let versions = history_at(report, shard as usize - 1)?;
        let changes = versions.windows(2).filter(|pair| {
            pair[0].generation == pair[1].generation && pair[0].owner != pair[1].owner
        });
        Some(changes.count())
    };
    let in_stall = |stall: &(u32, usize, Option<usize>)| moved_in_stall(report, *stall);
    let filed = |shard: u32| {
        (shard as usize)
            .checked_sub(1)
            .and_then(|at| history_at(report, at))
    };
    let moves = |shard: u32, moved: Option<usize>| match moved {
        Some(moved) => format!("shard {shard} moved {moved} times"),
        None if filed(shard).is_some() => {
            format!("shard {shard} holds a stall window outside its history")
        }
        None => format!("shard {shard} holds no single history"),
    };
    let windowed = volumes.stall_versions.iter().map(|&(shard, ..)| shard);
    let logged = (volumes.lost.iter().map(|&shard| ("lost volume", shard)))
        .chain(
            volumes
                .stalled
                .iter()
                .map(|&shard| ("stalled volume", shard)),
        )
        .chain(windowed.map(|shard| ("stall window", shard)));
    let mut rowless = logged.filter(|&(_, shard)| shard_row(report, shard).is_none());
    if let Some((log, shard)) = rowless.next() {
        let at = format!("a {log} of shard {shard}");
        return Err(Verdict::Fail(UNROWED, at));
    }
    let moved_twice =
        (volumes.stall_versions.iter()).find(|stall| in_stall(stall).is_none_or(|moves| moves > 1));
    if let Some(stall) = moved_twice {
        return Err(Verdict::Fail(MOVED_TWICE, moves(stall.0, in_stall(stall))));
    }
    // A waiting phase holds no device: a standby wait that ended `Exit::Fault` held one.
    if let Some(shard) = (report.shards.iter()).position(|shard| {
        shard
            .wait_exits
            .iter()
            .any(|wait| matches!(wait.exit, crate::host::Exit::Fault(_)))
    }) {
        return Err(Verdict::Fail(WAIT_DEVICE, format!("shard {}", shard + 1)));
    }
    if let Some(shard) = (report.shards.iter()).find(|shard| !shard.unmodeled_waits.is_empty()) {
        let at = format!(
            "shard {} {:?}",
            shard.placement.shard.get(),
            shard.unmodeled_waits
        );
        return Err(Verdict::Fail(WAIT_UNMODELED, at));
    }
    if let Some(failed) = unscripted_wait(report) {
        return Err(failed);
    }
    if let Some((shard, tenure, _)) = report.duties.torn.iter().find(|(.., shut)| !shut) {
        return Err(Verdict::Fail(
            TORN_KEPT,
            format!("shard {shard} tenure {tenure:?}"),
        ));
    }
    if log.unslotted > 0 {
        return Err(Verdict::Fail(
            UNSLOTTED,
            format!("{} reruns", log.unslotted),
        ));
    }
    if log.rerun_displaced > 0 {
        let at = format!("{} reruns", log.rerun_displaced);
        return Err(Verdict::Fail(RERUN_DISPLACED, at));
    }
    if log.lapsed_acted > 0 {
        return Err(Verdict::Fail(
            LAPSED_ACTED,
            format!("{} periods", log.lapsed_acted),
        ));
    }
    // The host health rule: in a stall scenario only a shard of a stalled volume, or of a host the script lost, may
    // change hands; a held process makes its host unhealthy only for a shard that names a standby elsewhere.
    // A log with no stalled volume reads the scenario's stall witness missing instead. A missing prober quorum blocks
    // a takeover and moves no shard, so the rule holds whatever the probers saw.
    let stall_only = matches!(
        report.config.scenario,
        Scenario::Stall | Scenario::Impaired | Scenario::ImpairedBrief | Scenario::ImpairedReread
    ) && !volumes.stalled.is_empty();
    let shards = 1..=report.shards.len() as u32;
    let losses = &report.evidence.losses;
    let healthy = |shard: &u32| {
        !volumes.stalled.contains(shard) && !volumes.lost.contains(shard) && !losses.host_of(*shard)
    };
    let moved_or_unfiled = |&shard: &u32| moved(shard) != Some(0);
    if stall_only && let Some(shard) = shards.filter(healthy).find(moved_or_unfiled) {
        return Err(Verdict::Fail(HEALTHY_MOVED, moves(shard, moved(shard))));
    }
    if stall_only && let Some((shard, _)) = unrowed {
        return Err(Verdict::Fail(HEALTHY_MOVED, moves(shard.get(), None)));
    }
    let shared = |shard: &&u32| scenario.reach(**shard as usize - 1) == Reach::Shared;
    let provided_for = volumes.lost.iter().filter(shared).count();
    let attempts: usize = (volumes.lost.iter().filter(shared))
        .filter_map(|&shard| {
            let at = (shard as usize).checked_sub(1)?;
            report.evidence.receipts.get(at)?.as_ref()
        })
        .map(|receipt| receipt.attempt as usize)
        .sum();
    let tokens: BTreeSet<&String> = volumes.provided.iter().map(|(token, _)| token).collect();
    if volumes.made > provided_for.max(attempts) || tokens.len() < volumes.provided.len() {
        let at = format!("{} volumes for {} lost", volumes.made, volumes.lost.len());
        return Err(Verdict::Fail(SECOND_VOLUME, at));
    }
    let unprovided = report.evidence.receipts.iter().flatten().find(|receipt| {
        let Phase::Created(volume) = receipt.phase else {
            return false;
        };
        receipt.judged.is_none() && !volumes.provided.contains(&(receipt.token(), volume))
    });
    if let Some(receipt) = unprovided {
        let at = format!("shard {}", receipt.request.shard.get());
        return Err(Verdict::Fail(UNPROVIDED, at));
    }
    if let Some(failed) = super::waves::checked(report) {
        return Err(failed);
    }
    if volumes.calls_at_release.is_some_and(|calls| calls > 0) {
        let at = format!("{:?} calls", volumes.calls_at_release);
        return Err(Verdict::Fail(CREATE_BEFORE_RELEASE, at));
    }
    // A crash cell whose flip landed strands the volume the flip displaced, the lost shard's first active volume.
    // A completed replacement retires the volume it displaces.
    let displaced = match scenario {
        Scenario::Replace(cell) if cell.strands() => match volumes.lost.first() {
            Some(&shard) => {
                let Some(versions) = filed(shard) else {
                    let at = format!("shard {shard} holds no single history");
                    return Err(Verdict::Fail(DISPLACED_STRANDED, at));
                };
                versions.first().map(|seeded| seeded.active)
            }
            None => None,
        },
        _ => None,
    };
    let stranded = (volumes.stranded.iter()).find(|&&volume| Some(volume) != displaced);
    if let Some(volume) = stranded {
        return Err(Verdict::Fail(
            STRANDED,
            format!("volume {}", volume.as_str()),
        ));
    }
    let windows = volumes.stall_versions.iter().map(|&(shard, ..)| shard);
    let windowed = windows.eq(volumes.stalled.iter().copied());
    let stalled_moves = volumes.stall_versions.first().and_then(in_stall);
    // `NO_TAKEOVER` requires at least one stall window because `all` returns true for an empty iterator. The same
    // owner holds the shard throughout each window.
    let unmoved = !volumes.stall_versions.is_empty()
        && (volumes.stall_versions.iter()).all(|stall| in_stall(stall) == Some(0));
    let stalled_rows: Vec<usize> = (volumes.stalled.iter())
        .filter_map(|&shard| shard_row(report, shard))
        .collect();
    // `all` holds over no row: a witness of a stalled shard's recovery asks a stalled row, so a run with no stalled
    // shard reaches none of them.
    let stalled = !stalled_rows.is_empty();
    // The impairment's blocker stands on each stalled shard, the one the script stalls: a `VolumeImpaired` blocker
    // of another shard reaches nothing.
    let impaired = stalled
        && (volumes.stalled.iter()).all(|&shard| {
            let mut blockers = recon.blockers.iter();
            blockers.any(|(_, of, blocker, _)| (*of, *blocker) == (shard, Blocker::VolumeImpaired))
        });
    let swept =
        |r: &Recovered| r.after_crash && r.sweep.is_some_and(|(of, served)| of > 0 && of == served);
    let warm = |row: usize| report.shards[row].recoveries.iter().any(swept);
    // `WARM_AFTER_STALL` requires a post-crash recovery with a whole sweep for each stall of a shard. The
    // recovery's tenure first appears in the shard's record inside the stall's span: from the version count at the
    // stall's start to the count at the shard's next stall, or to the history's end.
    let warm_behind = |at: usize| {
        let (shard, from, _) = volumes.stall_versions[at];
        let Some(row) = shard_row(report, shard) else {
            return false;
        };
        let Some(versions) = history_at(report, row) else {
            return false;
        };
        let mut later = volumes.stall_versions[at + 1..].iter();
        let next = later.find(|(of, ..)| *of == shard);
        let span = from..next.map_or(versions.len(), |&(_, begun, _)| begun);
        let first = |tenure: Tenure| {
            let named = |version: &ShardRecord| {
                super::owners::tenure_at(crate::failover::retire::Target::of(version)) == tenure
            };
            versions.iter().position(named)
        };
        (report.shards[row].recoveries.iter())
            .any(|r| swept(r) && first(r.tenure).is_some_and(|first| span.contains(&first)))
    };
    let warm_stalls =
        !volumes.stall_versions.is_empty() && (0..volumes.stall_versions.len()).all(warm_behind);
    // The successor's restart after the stall: the shard's last recovery is by a host other than its first owner
    // and its sweep received every object.
    let succeeded = |row: usize| {
        let versions = history_at(report, row);
        let last = report.shards[row].recoveries.last();
        let first = versions.and_then(|versions| versions.first());
        (first.zip(last)).is_some_and(|(first, last)| {
            last.host != first.owner
                && last
                    .sweep
                    .is_some_and(|(of, served)| of > 0 && of == served)
        })
    };
    let flipped_once = match report.evidence.replaced[..] {
        [(1, made)] => made == 1 || (made > 1 && made <= attempts),
        _ => false,
    };
    let replaced = vec![
        (volumes.lost.len() == 1, VOLUME_LOST),
        (flipped_once, FLIPS),
        (volumes.cold.len() == 1, COLD_START),
    ];
    if let Some(failed) = zone_outcome(report) {
        return Err(failed);
    }
    if let Some(failed) = super::cycles::broken(report) {
        return Err(failed);
    }
    let zones = &report.zones;
    let down = super::topology::Placing::SMALL.len();
    let returned = vec![
        (zones.restarts.len() == down, AZ_RESTARTS),
        (zones.acknowledged as usize == down, AZ_ACKNOWLEDGED),
        (fence_checked(report) == down, FENCE_CHECKED),
    ];
    // The shards whose blocker entered `named` in the run.
    let entered = |named: Blocker| -> BTreeSet<u32> {
        (recon.blockers.iter())
            .filter(|(_, _, blocker, _)| *blocker == named)
            .map(|(_, shard, ..)| *shard)
            .collect()
    };
    let suspected = entered(Blocker::SelfSuspect);
    let witnesses: Vec<(bool, &'static str)> = match scenario {
        Scenario::Restarts | Scenario::Reaches => Vec::new(),
        Scenario::Forged => {
            let refused = super::alarms::refused_tags(&report.alarm_log) >= 1;
            vec![(log.forged >= 1 && refused, FORGED)]
        }
        Scenario::ReconcilerNamespace | Scenario::ReconcilerRegressed => {
            // The aimed read was served, the one withdrawn incarnation's tick named the alarm of that read's kind, and
            // the actor's next incarnation opened a loop whose tick completed.
            use crate::failover::report::status::StoreAlarm;
            let alarm = match scenario {
                Scenario::ReconcilerNamespace => StoreAlarm::Namespace,
                _ => StoreAlarm::Regression,
            };
            vec![
                (recon.stale_reads == 1, RECONCILER_READ),
                (
                    recon.withdrawn_loops == 1
                        && recon.withdrawn_alarms == [alarm]
                        && matches!(recon.withdrawn_by[..], [(actor, ended)]
                            if (recon.ticked.iter()).any(|&(by, later)| by == actor && later > ended)),
                    LOOP_WITHDRAWN,
                ),
            ]
        }
        Scenario::Settle => vec![
            (census == report.shards.len(), FULL_CENSUS),
            (
                recon.fixpoint_ticks >= super::reconcile::FIXPOINT_TICKS,
                FIXPOINT_TICKS,
            ),
        ],
        Scenario::StandbySilent => {
            let silent = u64::from(recon.paused_ticks) * super::reconcile::TICK_ROUNDS;
            vec![(silent >= super::reconcile::SILENT_ROUNDS, SILENT_WINDOW)]
        }
        Scenario::HeldRing => {
            let moved = |shard: u32, holder: u64| {
                (log.takeovers.iter()).any(|attempt| {
                    let other = attempt.shard == shard && attempt.host != holder;
                    other && attempt.refused.is_none() && attempt.round <= RING_ROUNDS
                })
            };
            let [(first, h0), (second, h3)] = RING;
            vec![(moved(first, h0) && moved(second, h3), RING_MOVED)]
        }
        Scenario::Reenroll => vec![(taken.len() >= 3, TAKEOVERS), (needed >= 4, REENROLLED)],
        Scenario::UnheldLoss => {
            // H0's three shards, each with the host its record names standby when H0 is lost. Each has one takeover
            // that refused for want of a holder, by that host and behind its committed write, and one park of that
            // takeover's own successor: it began in the round of the refusal, it stands at the run's end, and no
            // process of the shard on that host ended behind the takeover's exit. The run's end reads those three
            // shards, and no other, with no serving owner, and the same three unserved with no blocker.
            use super::supervised::Supervised;
            use crate::failover::report::Ended;
            let named = [(1, 1004), (2, 1004), (3, 1006)];
            let mut refused: Vec<&Attempt> = (log.takeovers.iter())
                .filter(|attempt| attempt.refused.as_deref() == Some("Holder"))
                .collect();
            refused.sort_by_key(|attempt| attempt.shard);
            let committed = |attempt: &&Attempt| {
                let wrote = attempt.consumed.and_then(|consumed| consumed.wrote);
                wrote.is_some_and(|(record, landed)| landed && record.owner.get() == attempt.host)
            };
            let took = refused.iter().map(|attempt| (attempt.shard, attempt.host));
            let took = took.eq(named) && refused.iter().all(committed);
            let mut parks: Vec<_> = log
                .parks
                .iter()
                .filter(|park| park.exit == unheld)
                .collect();
            parks.sort_by_key(|park| park.shard);
            // A start keeps the label `Takeover` behind a later run that ended at a rerun or with no exit
            // (`supervise::Core::ended`), so the succession is read from the ends.
            let succeeds = |park: &super::handoff::Park| {
                let mut ends = (report.shards.iter())
                    .filter(|row| row.placement.shard.get() == park.shard)
                    .flat_map(|row| &row.supervised)
                    .filter_map(|entry| match *entry {
                        Supervised::End { host, label, .. } if host.get() == park.host => {
                            Some(label)
                        }
                        _ => None,
                    });
                ends.next_back() == Some(Some(Ended::Takeover))
            };
            let parked = parks.iter().map(|park| (park.shard, park.host)).eq(named)
                && (refused.iter().zip(&parks)).all(|(attempt, park)| {
                    park.round == attempt.round && park.left.is_none() && succeeds(park)
                });
            let idle = (report.evidence.settle.iter())
                .filter(|end| !end.serving)
                .map(|end| end.shard.get());
            let unnamed = (report.evidence.settled.iter())
                .filter(|end| !end.served && end.blocker.is_none())
                .map(|end| end.shard.get());
            vec![
                (took, UNHELD_REFUSED),
                (parked, UNHELD_PARKED),
                (idle.eq([1, 2, 3]) && unnamed.eq([1, 2, 3]), UNHELD_UNNAMED),
            ]
        }
        Scenario::SlotMoved => vec![(recon.slot_moved.is_some(), SLOT_MOVED)],
        Scenario::StandbyLoss => vec![(after_loss(Repair::Need(Need::Standby)) >= 1, REPLACED)],
        Scenario::DoubleLoss => vec![(fresh_hosts >= 2, FRESH_HOSTS)],
        Scenario::QuorumLoss => {
            // With H0 and H4 lost, s2's standby alone keeps its possible probers in one partition, so s2 is the
            // one shard whose blocker enters `quorum-unreachable`.
            let s2 = QUORUM_CELL as u32 + 1;
            let named = entered(Blocker::QuorumUnreachable) == BTreeSet::from([s2]);
            // H0's crash and H4's fire together; H4's outage spans the rounds from its crash to its return, on the
            // clock of the status rows' runs and of the episodes' firing rounds.
            let down = match log.fired[..] {
                [Some(h0), Some(h4), ..] if h0 == h4 => Some(h4),
                _ => None,
            };
            let outage = |round: u64| {
                down.is_some_and(|down| (down..down + QUORUM_DOWN_ROUNDS).contains(&round))
            };
            let blocked = (recon.runs.iter()).any(|&(shard, blocker, from, _)| {
                shard == s2 && blocker == Blocker::QuorumUnreachable && outage(from)
            });
            let first = history_at(report, QUORUM_CELL).and_then(|versions| versions.first());
            let standby = first.and_then(|first| first.standby);
            let moved = standby.is_some_and(|host| taken.contains(&(s2, host.get())));
            // The standby holds no tenure of s2 before its takeover, and recoveries are logged in run order, so its
            // first recovery of s2 is the takeover's. That recovery counts its rounds from the crash round of s2's
            // owner H0, which fired with H4's, to the round after the turn in which its session read active
            // (`Rise::active_at`). H4 returns at the first step `QUORUM_DOWN_ROUNDS` rounds or more after the crash,
            // ahead of that round's turn. A session that read active in H4's last outage turn therefore counts
            // `QUORUM_DOWN_ROUNDS`, and one that read active once H4 returned counts more.
            // A report that holds no row at s2's place holds no recovery of s2, and the takeover is unreached.
            let mut recoveries =
                (report.shards.get(QUORUM_CELL).into_iter()).flat_map(|row| row.recoveries.iter());
            let first = recoveries.find(|recovery| Some(recovery.host) == standby);
            let after = first.is_some_and(|recovery| {
                recovery.after_crash && down.is_some() && recovery.rounds > QUORUM_DOWN_ROUNDS
            });
            vec![
                (named && blocked, QUORUM_UNREACHABLE),
                (moved && after, TAKEOVERS),
            ]
        }
        Scenario::PartitionRepairAt => vec![
            (suspected == BTreeSet::from([1, 2]), SELF_SUSPECT),
            (taken.len() >= 2, TAKEOVERS),
        ],
        Scenario::PartitionRepair => vec![
            (taken.len() >= 3, TAKEOVERS),
            (needed >= 5, FIVE_DESIGNATIONS),
        ],
        Scenario::CensusFull => {
            // Both witnesses name s5: its own `CensusFull` rows and its own fresh host's takeover.
            let s5 = CENSUS_FULL_SHARD;
            let refused = (recon.fulls.iter()).filter(|full| full.0 == s5).count();
            let fresh = fresh_taken.iter().filter(|&&shard| shard == s5).count();
            vec![
                (recon.at_cap >= 1, AT_CAP),
                (refused >= 2, REFUSED_FULL),
                (fresh >= 1, FRESH_HOSTS),
            ]
        }
        Scenario::PastTarget => vec![
            (recon.refused_full >= 1, REFUSED_FULL),
            (recon.past_target >= 1, PAST_TARGET),
        ],
        Scenario::AttachSurvivor => {
            let again = (recon.designations.iter())
                .any(|d| d.attached && d.after_loss && d.repair == Repair::Need(Need::Fresh));
            vec![(again, REDESIGNATED)]
        }
        Scenario::AttachClosed => {
            let shard = ATTACH_CELL as u32 + 1;
            // A report that holds no row at the cell's place names no volume of the shard: the witness reads no
            // version and stays unreached.
            let volume = (report.shards.get(ATTACH_CELL)).map(|row| row.placement.volume);
            let versions = volume.map_or(&[][..], |volume| {
                super::oracles::versions_of(&report.evidence.volume_histories, volume)
            });
            let first = history_at(report, ATTACH_CELL).and_then(|records| records.first());
            let third = first.and_then(|first| super::oracles::third_attach(versions, first));
            // The third attach's host is reclaimed whole: the loop's `End` step and an in-place `Ended` commit, the
            // owner's drop of the ended entry's pair, the loop's `Detach` and `ReleaseAttach` steps after the `End` in
            // that order, and the commit that marks the entry `Gone`. The commits are those of the seeded entry: the
            // history the predicates read keeps, of the third host's entries and pairs, the seeded entry's alone.
            let seeded = third.and_then(|third| Some((third, versions.first()?.1.live(third)?)));
            let versions: Vec<(u64, records::VolumeRecord)> = (versions.iter())
                .map(|(version, record)| {
                    let mut record = record.clone();
                    if let Some((third, seq)) = seeded {
                        let other = |host: Host, attach: u32| host == third && attach != seq;
                        record.events.retain(|event| !other(event.host, event.seq));
                        record.pairs.retain(|pair| !other(pair.host, pair.attach));
                    }
                    (*version, record)
                })
                .collect();
            let versions = versions.as_slice();
            let reclaimed = seeded.is_some_and(|(third, _)| {
                let phases = (recon.reclaims.iter())
                    .filter(|&&(of, _, host)| (of, host) == (shard, third.get()))
                    .map(|&(_, phase, _)| phase);
                let mut phases = phases.skip_while(|phase| *phase != Reclaim::End);
                let ordered = [Reclaim::End, Reclaim::Detach, Reclaim::Release]
                    .into_iter()
                    .all(|due| phases.any(|phase| phase == due));
                ordered
                    && super::oracles::attach_ended(versions, third)
                    && super::oracles::ended_pair_dropped(versions, third)
                    && super::oracles::ended_entry_gone(versions, third)
            });
            vec![(reclaimed, ATTACH_CLOSED)]
        }
        Scenario::Foreign | Scenario::ForeignAttach => {
            vec![(blocked(Blocker::RetirementRequested) >= 1, RETIREMENT)]
        }
        Scenario::EarlierFormat { .. } => {
            // The operator served s3's request, and one tenure started the spare cold, on the named standby's host.
            // A report that holds no row at s3's place names no standby and no activation of it, and the spare's
            // service is unreached.
            let standby = report.shards.get(FAULTED).map(|row| row.standby);
            spare_served(report, standby)
        }
        Scenario::StandbyAcrossFlip => {
            // The operator served s3's request with the spare on the host the loop's step recorded, the flip
            // applied inside that step with the step's volume write committed behind it, and the step's row waits
            // for an owner that is not ready: the verdict the loop gives the step's refusal.
            let across = recon.across;
            let mut witnesses = spare_served(report, across.map(|across| across.host));
            let refused =
                StepVerdict::Wait(crate::failover::zone_loop::actuate::Reason::OwnerNotReady);
            witnesses.push((across.is_some_and(|across| across.crossed), FLIP_ACROSS));
            witnesses.push((
                across.is_some_and(|across| across.verdict == Some(refused)),
                RECORD_REFUSED,
            ));
            witnesses
        }
        Scenario::Racing => vec![
            (recon.condition >= 1, CONDITION),
            (recon.expired() >= 1, STALE_DESIGNATION),
            (recon.contended >= 1, CONTENDED),
        ],
        Scenario::Crash(_) => vec![(!recon.crashed.is_empty(), CRASH_CELL)],
        Scenario::DeposedCandidate => {
            // The witness requires a designation of s0's seeded owner as s0's standby after the loss, made while that
            // owner was unattached to the volume. The match requires both s0's shard row and its first history entry.
            let shard = report.shards.first().map(|row| row.placement.shard.get());
            let first = history_at(report, 0).and_then(|versions| versions.first());
            let owner = first.map(|first| first.owner.get());
            let named = (recon.designations.iter()).any(|named| {
                (Some(named.shard), Some(named.host)) == (shard, owner)
                    && named.repair == Repair::Need(Need::Standby)
                    && named.after_loss
                    && !named.attached
            });
            vec![(named, DEPOSED_NAMED)]
        }
        Scenario::Impaired => vec![
            (windowed && volumes.stalled.len() == 1, VOLUME_STALLED),
            (impaired, IMPAIRED),
            (stalled_moves == Some(1), STALLED_TAKEOVER),
            (
                stalled && stalled_rows.iter().all(|&row| succeeded(row)),
                RESTART_AFTER_STALL,
            ),
        ],
        Scenario::ImpairedBrief => vec![
            (windowed && volumes.stalled.len() == 1, VOLUME_STALLED),
            (impaired, IMPAIRED),
            (stalled_moves == Some(0), NO_TAKEOVER),
            (
                stalled && stalled_rows.iter().all(|&row| warm(row)),
                WARM_AFTER_STALL,
            ),
            (
                // `all` holds over no shard: a run with no stalled shard refused no nomination.
                !volumes.stalled.is_empty()
                    && (volumes.stalled.iter()).all(|&shard| refused_stale(report, shard)),
                STALE_NOMINATIONS,
            ),
        ],
        Scenario::ImpairedReread => {
            // Each stalled shard's witness takes that shard's stall window; a shard with no window reaches none.
            let taken: Vec<(bool, bool, bool)> = (volumes.stalled.iter().zip(&stalled_rows))
                .map(|(&shard, &row)| {
                    let window = (volumes.stall_versions.iter()).find(|&&(of, ..)| of == shard);
                    window.map_or((false, false, false), |&(_, from, until)| {
                        taken_behind_bump(report, row, (from, until))
                    })
                })
                .collect();
            vec![
                (windowed && volumes.stalled.len() == 1, VOLUME_STALLED),
                (impaired, IMPAIRED),
                (
                    stalled && taken.iter().all(|(moved, ..)| *moved),
                    CURRENT_TAKEOVER,
                ),
                (
                    stalled && taken.iter().all(|(_, unserved, _)| *unserved),
                    SUPERSEDED_UNSERVED,
                ),
                (
                    stalled && taken.iter().all(|(.., warm)| *warm),
                    WARM_AFTER_STALL,
                ),
            ]
        }
        Scenario::Wave { .. } | Scenario::WaveCase(_) => super::waves::witnesses(report),
        Scenario::PlannedHandoff | Scenario::PlannedHandoffEnded => {
            super::waves::handoff_witnesses(report)
        }
        Scenario::HandoffFault(fault) => super::waves::fault_witnesses(report, fault),
        Scenario::HandoffWave { .. } => super::waves::behind_witnesses(report),
        Scenario::SharedStall => vec![
            (windowed && volumes.stalled.len() == 1, VOLUME_STALLED),
            (stalled_moves == Some(0), NO_TAKEOVER),
            (blocked(Blocker::DeviceFailureHold) >= 1, DEVICE_HOLD),
            (
                stalled && stalled_rows.iter().all(|&row| warm(row)),
                WARM_AFTER_STALL,
            ),
            (
                stalled_neighbours(report).is_some_and(|kept| {
                    !kept.is_empty() && kept.iter().all(|shard| !log.exempt.contains(shard))
                }),
                KEPT_NEIGHBOURS,
            ),
        ],
        Scenario::Stall => vec![
            (windowed && !volumes.stalled.is_empty(), VOLUME_STALLED),
            (unmoved, NO_TAKEOVER),
            (blocked(Blocker::DeviceFailureHold) >= 1, DEVICE_HOLD),
            (warm_stalls, WARM_AFTER_STALL),
        ],
        Scenario::LostAlone => replaced,
        Scenario::SingleLoss(case) => super::lost::witnesses(report, case),
        Scenario::Correlated => {
            let mut witnesses = replaced;
            witnesses.push((volumes.latched == 1, HOLD_LATCHED));
            witnesses.push((volumes.released == 1, HOLD_RELEASED));
            witnesses
        }
        Scenario::CorrelatedLate => {
            let mut witnesses = replaced;
            witnesses.push((volumes.latched_at_create == 1, LATCHED_AT_CREATE));
            witnesses.push((volumes.released == 1, HOLD_RELEASED));
            witnesses
        }
        Scenario::Replace(cell) => {
            let mut witnesses = replaced;
            witnesses.push((!volumes.crashed.is_empty(), CRASH_CELL));
            if cell.strands() {
                let listed = displaced.is_some_and(|volume| volumes.stranded == [volume]);
                witnesses.push((listed, DISPLACED_STRANDED));
            }
            witnesses
        }
        Scenario::ZoneLoss => {
            let mut witnesses = vec![(zones.returned && zones.unplaced.len() == down, AZ_DOWN)];
            witnesses.extend(returned);
            witnesses
        }
        Scenario::ZoneImpaired => {
            let retained = volumes.retained as usize == down && zones.impaired.len() == down;
            let mut witnesses = vec![(zones.returned, AZ_DOWN), (retained, AZ_IMPAIRED)];
            witnesses.extend(returned);
            witnesses
        }
        Scenario::ZonePaused => {
            let ends: BTreeSet<(u32, u64)> = zones.ended.iter().copied().collect();
            let leftover: BTreeSet<(u32, u64)> = zones.leftover.iter().copied().collect();
            // The run's shape fixes the expected shard and host pairs, whichever owner the report's rows name.
            let shape = &report.config.shape;
            let seeded = |member: usize, owner_only: bool| -> BTreeSet<(u32, u64)> {
                let host = shape.host_of(member).map(Host::get);
                (0..shape.shards as usize)
                    .filter_map(|at| shape.seeded(at))
                    .filter(|placement| {
                        placement.owner == member || (!owner_only && placement.standby == member)
                    })
                    .filter_map(|placement| Some((placement.shard.get(), host?)))
                    .collect()
            };
            let mut witnesses = vec![(zones.returned, AZ_DOWN)];
            if log.nominations > 0 {
                // The scenario pauses member 0. For each shard member 0 owns at boot, the witness requires exactly one
                // `End` at or after the first nomination matching the shard and host, the first matching
                // `ReleaseAttach` after that `End`, and no leftover entry of that shard and host.
                let paused = seeded(0, true);
                let rounds = |shard: u32, host: u64, mark: bool| -> Vec<u64> {
                    use crate::failover::zone_loop::plan::Step;
                    (recon.outcomes.iter())
                        .filter(|row| row.advanced())
                        .filter(|row| match row.step {
                            Step::End {
                                shard: of,
                                host: at,
                                ..
                            } => !mark && (of.get(), at.get()) == (shard, host),
                            Step::ReleaseAttach {
                                shard: of,
                                host: at,
                            } => mark && (of.get(), at.get()) == (shard, host),
                            _ => false,
                        })
                        .map(|row| row.round)
                        .collect()
                };
                let fenced = !paused.is_empty()
                    && paused.iter().all(|&(shard, host)| {
                        let mut named = (log.addressed_witnesses.iter())
                            .filter(|witness| witness.2 == shard && witness.3.owner.get() == host);
                        let nominated = named.next().map(|witness| witness.0);
                        let (ended, marked) =
                            (rounds(shard, host, false), rounds(shard, host, true));
                        let ordered = matches!(
                            (nominated, ended.as_slice(), marked.first()),
                            (Some(nominated), &[ended], Some(&marked))
                                if nominated <= ended && ended < marked
                        );
                        ordered && !leftover.contains(&(shard, host))
                    });
                witnesses.push((log.withdrawals.len() >= 3, WITHDRAWN));
                witnesses.push((fenced, FENCED_ENDS));
            } else {
                // At zero nominations, the expected outage leftovers are the shard and host pairs the boot layout
                // assigns to `zones::STANDBY_LOST` as owner or standby.
                let lost = seeded(super::zones::STANDBY_LOST, false);
                // Each committed end requires exactly one planned `End` tick for the same shard and host.
                let mut planned: Vec<(u32, u64)> = (zones.end_ticks.iter())
                    .map(|&(shard, host, ..)| (shard, host))
                    .collect();
                planned.sort_unstable();
                let mut committed = zones.ended.clone();
                committed.sort_unstable();
                let served = !planned.is_empty()
                    && planned == committed
                    && zones.end_ticks.iter().all(|tick| tick.3);
                let exact = !ends.is_empty()
                    && ends == leftover
                    && zones.down_ends.is_empty()
                    && zones.ended.len() == ends.len()
                    && leftover == lost
                    && zones.leftover.len() == leftover.len();
                let every = |count: usize| count > 0 && count == zones.leftover.len();
                witnesses.extend([
                    (exact, LEFTOVER_ENDS),
                    (served, SERVED_ENDS),
                    (every(zones.dropped), LEFTOVER_DROPS),
                    (every(zones.detached), LEFTOVER_DETACHES),
                ]);
            }
            witnesses.extend(returned);
            witnesses
        }
        Scenario::ZoneDeposed => {
            let mut witnesses = vec![(zones.returned, AZ_DOWN)];
            witnesses.extend(returned);
            let refused = (zones.deposed.iter()).any(|(.., check, _)| super::zones::deposed(check));
            witnesses.push((refused, AZ_DEPOSED));
            witnesses
        }
        Scenario::OwnerPause | Scenario::OwnerIsolation => vec![
            (taken.len() >= 3, TAKEOVERS),
            (log.withdrawals.len() >= 3, WITHDRAWN),
        ],
        Scenario::SupervisedKill => super::supervised::kill_witnesses(report),
        Scenario::StoreUnknown(_)
        | Scenario::PageRegressed
        | Scenario::RecordRegressed
        | Scenario::RecordNamespace => {
            let faulted = report.duties.faulted.as_ref();
            let shard = DUTY_SHARD;
            let host = DUTY_HOST;
            let reported =
                |of: &dyn Fn(&SealedStore) -> bool| log.sealed_stores(host, shard).any(of);
            let cause = crate::failover::serving::Cause::Regression;
            let regressed = report.duties.exits.iter().any(|(at, tenure, exit, _)| {
                *at == shard
                    && faulted.is_some_and(|f| f.tenure == *tenure && f.withdrawal == Some(cause))
                    && *exit == crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn)
            });
            // The cell's write took the timeout, and a regression scenario's duties store served its stale read.
            let faulted_write = match scenario {
                Scenario::StoreUnknown(cell) => Some(cell.write),
                Scenario::PageRegressed => Some(DutyWrite::Page),
                _ => None,
            };
            let stale = matches!(
                scenario,
                Scenario::PageRegressed | Scenario::RecordRegressed | Scenario::RecordNamespace
            );
            let fault = faulted.is_some_and(|f| {
                f.taken && f.timed_out == faulted_write && (f.stale_served || !stale)
            });
            let mut witnesses = vec![(taken.len() >= 3, TAKEOVERS), (fault, DUTY_FAULT)];
            // The withdrawn tenure's owner shut down at its teardown, and the same host's next incarnation recovered
            // the shard at the next attempt and swept it whole. The host is the one of the withdrawn tenure's own
            // recovery, so a report with no recovery of that tenure reads the witness missing, as does one that
            // holds no row at the cell's place.
            let reran = faulted
                .zip(report.shards.get(DUTY_CELL))
                .is_some_and(|(f, row)| {
                    let next = super::Tenure {
                        a: f.tenure.a + 2,
                        ..f.tenure
                    };
                    let recoveries = &row.recoveries;
                    let withdrawn = recoveries
                        .iter()
                        .find(|recovery| recovery.tenure == f.tenure);
                    let host = withdrawn.map(|recovery| recovery.host);
                    report.duties.torn.contains(&(shard, f.tenure, true))
                        && recoveries.iter().any(|recovery| {
                            recovery.tenure == next
                                && Some(recovery.host) == host
                                && recovery
                                    .sweep
                                    .is_some_and(|(of, served)| of > 0 && of == served)
                        })
                });
            match scenario {
                Scenario::PageRegressed => {
                    witnesses.push((regressed, REGRESSION_WITHDRAWN));
                    witnesses.push((reran, REGRESSION_RERAN));
                }
                Scenario::RecordNamespace => {
                    let alarmed =
                        reported(&|store| store.watermark == report::Watermark::Namespace);
                    witnesses.push((alarmed, NAMESPACE_REPORTED));
                    witnesses.push((reran, NAMESPACE_RERAN));
                }
                Scenario::RecordRegressed => {
                    witnesses.push((regressed, REGRESSION_WITHDRAWN));
                    witnesses.push((reran, REGRESSION_RERAN));
                    let alarmed =
                        reported(&|store| store.watermark == report::Watermark::Regression);
                    witnesses.push((alarmed, REGRESSION_REPORTED));
                }
                _ => {
                    let acknowledged = faulted.is_some_and(|f| f.acknowledged_at.is_some());
                    witnesses.push((acknowledged, DUTY_ACKNOWLEDGED));
                    let counted = reported(&|store| store.unknown.is_some_and(|count| count > 0));
                    witnesses.push((counted, UNKNOWN_REPORTED));
                }
            }
            witnesses
        }
        Scenario::HostLoss => vec![
            (taken.len() >= 3, TAKEOVERS),
            (hosts.len() >= 2, TAKEOVER_HOSTS),
            // Two takeovers of one host whose loads the round loop stepped in the same rounds.
            (twice && log.overlapped >= 1, TWO_LOADS),
            (
                log.loads_beside_service >= 1 && log.served_beside_load >= 1,
                BESIDE_SERVICE,
            ),
            (log.host_losses >= 1, HOST_LOSSES),
        ],
        Scenario::PartitionLossAt => vec![
            (log.host_losses >= 3, PARTITION_LOST),
            (log.repair_demands >= 1, REPAIR_DEMAND),
        ],
        Scenario::PartitionLoss => vec![
            (log.host_losses >= 2, PARTITION_LOST),
            (taken.len() >= 3, TAKEOVERS),
        ],
        Scenario::FalseSuspicion => vec![(log.vetoes >= 1 && log.contested >= 1, VETO)],
        Scenario::UnknownBump => {
            // H3's report carries s3's entry in phase `Held` with the restart its bump refused: a hold, with the
            // store class of an unknown reply. Every store error refuses the bump as a hold, so the class is what
            // names the unknown reply. s3's named standby, H0, takes it over.
            let held =
                (log.held.iter().zip(&log.held_recovery)).any(|(&(_, host, shard), recovery)| {
                    (host, shard) == (UNKNOWN_HOST, 4)
                        && matches!(
                            recovery,
                            (
                                Some(report::RecoveryKind::Restart),
                                Some(report::RecoveryOutcome::Refused),
                                Some(report::RecoveryCheck::Bump),
                                Some(report::RecoveryNext::Hold),
                                Some(report::StoreClass::Unknown)
                            )
                        )
                });
            vec![
                (log.host_losses >= 1, HOST_LOSSES),
                (held, HELD_UNKNOWN),
                (taken == [(4, UNKNOWN_STANDBY)], TAKEOVERS),
            ]
        }
        Scenario::Handoff | Scenario::HandoffEnded => handed_off(report),
        Scenario::PlaneOutage => super::oracles::plane_witnesses(report),
        Scenario::StoreOutage => super::oracles::store_outage_witnesses(report),
        Scenario::StoreLatency => super::oracles::store_latency_witnesses(report),
        Scenario::EnrollOutage => super::oracles::enroll_outage_witnesses(report),
        Scenario::ServingOutage | Scenario::ServingLatency | Scenario::ServingUnknown => {
            super::oracles::serving_witnesses(report)
        }
        Scenario::Restart(cell) => super::oracles::restart_witnesses(report, cell),
        Scenario::ColdFallback(cell) => {
            let mut witnesses = fallback_witnesses(report, cell.damaged());
            if cell == Fallback::Publishing {
                witnesses.push((published_behind_a_drop(report), COLD_PUBLISHED));
            }
            witnesses
        }
        Scenario::Takeover(cell) => super::oracles::takeover_witnesses(report, cell),
        Scenario::Successive(cell) => super::oracles::successive_witnesses(report, cell),
        Scenario::Cycles => super::cycles::witnesses(report),
    };
    // The dependency-fault judgment and the prober premise stand behind the witnesses: a listed report's witnesses
    // are built ahead of the judgment's count ceiling, and reading a witness returns nothing, so the judgment's
    // verdict and the premise's stand ahead of a missing witness.
    //
    // The prober premise. A fresh host designated without a prober quorum cannot take its shard over: the shard ends
    // unserved and the scenario's witnesses stay unreached. The blocked takeover makes no volume and no receipt,
    // admits no restart, strands no volume, commits nothing in a stopped zone and changes no serving tenure's tables.
    // So each outcome above holds whatever the probers saw, as does each failure the dependency-fault judgments
    // return other than the unrecovered shard, and each fails the run ahead of the premise. The premise's `Unrun`
    // replaces the unrecovered shard, a dependency-fault judgment that reads `Unrun` and a missing witness. Those
    // judgments return their first verdict, with or without a failed premise: one that reads `Unrun` stands ahead of
    // the judgments behind it, and so does an unrecovered shard ahead of a later shard, which the premise's arm reads.
    let degraded = super::oracles::degraded(report);
    let unrecovered = super::oracles::UNRECOVERED;
    let outranks =
        |failed: &&Verdict| matches!(failed, Verdict::Fail(rule, _) if *rule != unrecovered);
    if let Some(failed) = degraded.as_ref().filter(outranks) {
        return Err(failed.clone());
    }
    if scenario.repairs() && recon.premise_failed {
        // Behind an unrecovered shard a later one may end under a blocker whose fault lapsed, which no missing quorum
        // causes: it fails the run here.
        let masks = |failed: &Verdict| failed.rule() == Some(unrecovered);
        let lapsed = degraded
            .filter(masks)
            .and_then(|_| super::oracles::unexcused(report));
        return Err(lapsed.unwrap_or(Verdict::Unrun(PROBER_PREMISE)));
    }
    if let Some(failed) = degraded {
        return Err(failed);
    }
    // A settled run earns credit once its fixpoint count covered the window, over which LOOP-FIXPOINT judged its
    // loops' writes and calls.
    let mut witnesses = witnesses;
    let settled = (recon.settle).is_some_and(|phase| phase.turns.is_some());
    let counted = recon.fixpoint_ticks >= super::reconcile::FIXPOINT_TICKS;
    if settled && !counted && scenario != Scenario::Settle {
        witnesses.push((false, FIXPOINT_TICKS));
    }
    Ok(witnesses)
}

/// The required outcome of a host scenario: the first broken outcome, then the first missing witness its scenario
/// names, as `Unrun`, and `Pass` when every witness was reached.
pub(crate) fn expected(report: &super::Report) -> super::Verdict {
    match outcome(report) {
        Err(broken) => broken,
        Ok(witnesses) => match witnesses.into_iter().find(|(reached, _)| !reached) {
            Some((_, missing)) => super::Verdict::Unrun(missing),
            None => super::Verdict::Pass,
        },
    }
}

/// The situations a host scenario requires, each with whether the run reached it: the witnesses its required
/// outcome names, empty when an outcome broke first.
pub(crate) fn situations(report: &super::Report) -> Vec<(bool, &'static str)> {
    outcome(report).unwrap_or_default()
}

/// [`Scenario::ColdFallback`] uses committed shard-record versions and recoveries for `FAULTED` as evidence. The
/// drop spans two consecutive versions with the same tenure: the first names a checkpoint and a suffix with
/// `certified > start`, and the second names no checkpoint. The cold reopening is the shard's last recovery, on
/// `shard.owner`, in the same generation one attempt after the drop, with a sweep of `(0, 0)`.
/// The damaged arm requires exactly one `Settle` row for the shard with `serving` set, and the history's last
/// record must carry that recovery's tenure and host.
pub(super) fn fallback_witnesses(
    report: &super::Report,
    damaged: bool,
) -> Vec<(bool, &'static str)> {
    let unreached = match damaged {
        true => vec![(false, CHECKPOINT_DROPPED), (false, COLD_REOPENED)],
        false => vec![(false, SUFFIX_RESTORED)],
    };
    let Some(id) = (report.shards.get(FAULTED)).map(|shard| shard.placement.shard) else {
        return unreached;
    };
    let Some((versions, _)) = paired(report, id.get()) else {
        return unreached;
    };
    let tenure = |record: &ShardRecord| (record.generation.get(), u64::from(record.attempts) * 2);
    let certified = |record: &ShardRecord| {
        let suffixes = record.ancestry.as_slice().iter();
        record.checkpoint.is_some() && suffixes.into_iter().any(|s| s.certified > s.start)
    };
    let shard = &report.shards[FAULTED];
    let seeded = versions.first().map(|seed| seed.generation);
    let first = admitted_drops(report, id, versions)
        .find(|&(clear, _)| Some(versions[clear].generation) == seeded);
    let drop = first
        .filter(|&(clear, drop)| {
            certified(&versions[clear - 1]) && drop.cause == crate::oracle::LoadCause::Saved
        })
        .map(|(clear, _)| clear);
    let last = shard
        .recoveries
        .last()
        .filter(|last| last.host == shard.owner);
    if damaged {
        let mut settled = (report.evidence.settle.iter()).filter(|row| row.shard == id);
        let serving = matches!((settled.next(), settled.next()), (Some(row), None) if row.serving);
        // A later version with an empty checkpoint corroborates the owner's final recovery at tenure (g, a + 2),
        // where (g, a) is the post-drop tenure.
        let reopened = drop.zip(last).is_some_and(|(clear, last)| {
            let cleared = &versions[clear];
            let (g, a) = tenure(cleared);
            let redesignated = |record: &ShardRecord| {
                let standby = cleared.standby;
                ShardRecord { standby, ..*record } == *cleared
            };
            let bumped = bump_at(versions, last.tenure).is_some_and(|bump| {
                let between = versions.get(clear + 1..bump);
                between.is_some_and(|between| between.iter().all(redesignated))
                    && versions[bump].owner == last.host
            });
            let ended = versions.last().is_some_and(|record| {
                tenure(record) == (last.tenure.g, last.tenure.a) && record.owner == last.host
            });
            (last.tenure.g, last.tenure.a) == (g, a + 2)
                && bumped
                && ended
                && serving
                && last.sweep == Some((0, 0))
                && shard.judged == super::oracles::Judged::Passed
        });
        return vec![
            (drop.is_some(), CHECKPOINT_DROPPED),
            (reopened, COLD_REOPENED),
        ];
    }
    let restored = last.is_some_and(|last| {
        let bump = bump_at(versions, last.tenure).map(|bump| &versions[bump]);
        let bump = bump.filter(|bump| bump.owner == last.host);
        let served =
            (last.sweep).is_some_and(|(eligible, served)| eligible > 0 && served == eligible);
        served && bump.is_some_and(certified)
    });
    let cleared = (versions.windows(2))
        .any(|pair| pair[0].checkpoint.is_some() && pair[1].checkpoint.is_none());
    vec![(!cleared && restored, SUFFIX_RESTORED)]
}

fn published_behind_a_drop(report: &super::Report) -> bool {
    let shard = FAULTED as u32 + 1;
    let Some((id, (versions, _))) = row_of(report, shard)
        .map(|row| row.placement.shard)
        .zip(paired(report, shard))
    else {
        return false;
    };
    let clear = admitted_drops(report, id, versions).next();
    clear.is_some_and(|(clear, _)| {
        versions[clear..].iter().any(|version| {
            let tenure = super::owners::tenure_at(crate::failover::retire::Target::of(version));
            version.checkpoint.is_some_and(|named| {
                named.session == super::degraded::fence_of(tenure)
                    && captured_by(report, shard, named).is_some()
            })
        })
    })
}

fn admitted_drops<'r>(
    report: &'r super::Report,
    shard: crate::net::ownership::Shard,
    versions: &'r [ShardRecord],
) -> impl Iterator<Item = (usize, &'r super::Dropped)> {
    let row = row_of(report, shard.get());
    let activated = report.activated(shard);
    let stored = paired(report, shard.get()).map(|(_, stored)| stored);
    (1..versions.len()).filter_map(move |clear| {
        let pair = (
            &versions[..clear - 1],
            &versions[clear - 1],
            &versions[clear],
        );
        let version = stored.and_then(|stored| stored.get(clear).copied());
        let drop = drop_of((row, &activated), &report.evidence.drops, pair, version)?;
        Some((clear, drop))
    })
}

/// `drop_of` requires the checkpoint's session value to encode an earlier activated epoch in `cleared`'s generation.
/// `drop_of` also requires each record of `ahead`, the versions committed before `named` in the same history row,
/// to carry `cleared`'s generation or a lower one. `drop_of` requires `activated` to hold exactly one entry
/// with `cleared`'s tenure, and that entry's host to equal `cleared.owner`.
fn drop_of<'d>(
    (row, activated): (Option<&super::ShardReport>, &[(Tenure, Host)]),
    drops: &'d [super::Dropped],
    (ahead, named, cleared): (&[ShardRecord], &ShardRecord, &ShardRecord),
    version: Option<u64>,
) -> Option<&'d super::Dropped> {
    let tenure = super::owners::tenure_at(crate::failover::retire::Target::of(cleared));
    let earlier = named.checkpoint.is_some_and(|captured| {
        let (generation, epoch) = (captured.session >> 32, captured.session as u32);
        crate::storage::Session::is_activated(captured.session)
            && generation == cleared.generation.get()
            && u64::from(epoch) < u64::from(cleared.attempts) * 2
    });
    if !earlier || *cleared != emptied(named) {
        return None;
    }
    let refused = row.is_some_and(|row| {
        let mut held = (activated.iter()).filter(|(of, _)| *of == tenure);
        matches!((held.next(), held.next()), (Some((_, host)), None) if *host == cleared.owner)
            && row
                .recoveries
                .iter()
                .all(|recovered| recovered.tenure != tenure)
    });
    let mut recorded =
        (drops.iter()).filter(|drop| drop.shard == cleared.shard && Some(drop.version) == version);
    let (Some(drop), None) = (recorded.next(), recorded.next()) else {
        return None;
    };
    let matched = drop.tenure == tenure && Some(drop.checkpoint) == named.checkpoint;
    let receipts =
        (drops.iter()).filter(|drop| drop.shard == cleared.shard && drop.tenure == tenure);
    let once = receipts.count() == 1;
    let newest = || (ahead.iter()).all(|record| record.generation <= cleared.generation);
    (refused && matched && once && drop.cause.counts() && newest()).then_some(drop)
}

pub(super) fn emptied(named: &ShardRecord) -> ShardRecord {
    ShardRecord {
        checkpoint: None,
        cut: 0,
        ancestry: Default::default(),
        ..*named
    }
}

/// `shard_row` maps one-based shard IDs to zero-based indices in `report.shards`.
fn shard_row(report: &super::Report, shard: u32) -> Option<usize> {
    let row = usize::try_from(shard).ok()?.checked_sub(1)?;
    (row < report.shards.len()).then_some(row)
}

/// `history_at` returns `Some(versions)` when row `at` exists, exactly one evidence history matches the row's shard
/// ID, and that history holds at least one record, each with that ID.
pub(super) fn history_at(report: &super::Report, at: usize) -> Option<&[ShardRecord]> {
    let id = report.shards.get(at)?.placement.shard;
    let mut histories = (report.evidence.histories.iter()).filter(|(of, _)| *of == id);
    let (Some((_, versions)), None) = (histories.next(), histories.next()) else {
        return None;
    };
    let filed = !versions.is_empty() && versions.iter().all(|record| record.shard == id);
    filed.then_some(versions)
}

/// The kept-neighbours witness treats another shard as a neighbour when its first history record names the same
/// owner as the sole stalled shard's first history record.
fn stalled_neighbours(report: &super::Report) -> Option<Vec<u32>> {
    let [stalled] = report.volumes.stalled[..] else {
        return None;
    };
    let first = |at: usize| history_at(report, at).map(|versions| versions[0]);
    let at = (report.shards.iter()).position(|row| row.placement.shard.get() == stalled)?;
    let owner = first(at)?.owner;
    let rows = (0..report.shards.len()).filter(|&other| other != at);
    let owned = rows
        .filter_map(first)
        .filter(|record| record.owner == owner);
    Some(owned.map(|record| record.shard.get()).collect())
}

fn stored_versions(
    report: &super::Report,
    shard: crate::net::ownership::Shard,
    records: usize,
) -> Option<&[u64]> {
    let mut rows = (report.evidence.shard_versions.iter()).filter(|(of, _)| *of == shard);
    let (Some((_, stored)), None) = (rows.next(), rows.next()) else {
        return None;
    };
    let consecutive = stored
        .windows(2)
        .all(|pair| pair[0].checked_add(1) == Some(pair[1]));
    let first = crate::storage::store::Version::FIRST.get();
    let storable = stored.first().is_none_or(|&version| version == first);
    (stored.len() == records && consecutive && storable).then_some(&stored[..])
}

pub(super) fn handed_off(report: &super::Report) -> Vec<(bool, &'static str)> {
    let log = &report.hosts;
    let ended = report.config.scenario == Scenario::HandoffEnded;
    let Some(handed) = (log.handoffs.iter()).find(|handed| {
        handed.committed && handed.ended == ended && handed.exit == Some(crate::host::Exit::Stopped)
    }) else {
        return vec![(false, HANDED_OFF)];
    };
    let shard = handed.shard;
    // A report that holds no row of the handed shard holds no recovery of it, and the witnesses that read one are
    // unreached.
    let last = row_of(report, shard).and_then(|row| row.recoveries.last());
    // The recovery is a later tenure than the one the transfer's record names, the outgoing generation at the
    // attempt the transfer committed: the target serves from a bump of its own, and a designated host from its
    // takeover's. A row that names no committed attempt names no such tenure.
    let written = (handed.attempts).map(|attempts| (handed.tenure.g, u64::from(attempts) * 2));
    let full = |host: u64| {
        last.is_some_and(|last| {
            last.host.get() == host
                && written.is_some_and(|written| (last.tenure.g, last.tenure.a) > written)
                && last
                    .sweep
                    .is_some_and(|(of, served)| of > 0 && of == served)
        })
    };
    if !ended {
        let changed =
            (log.role_changes.iter()).any(|&(_, of, host)| of == shard && host == handed.to);
        let arm =
            (report.volumes.arm.iter()).any(|&(of, host, _)| of == shard && host == handed.to);
        return vec![
            (true, HANDED_OFF),
            (changed && arm && full(handed.to), TARGET_SERVED),
        ];
    }
    let parked = log.parks.iter().any(|park| {
        park.shard == shard
            && park.host == handed.to
            && park.exit
                == crate::host::Exit::Refused(crate::host::Refusal::Restart(
                    crate::failover::restart::Check::Local(crate::failover::restart::Local::Ended),
                ))
            && park.left.as_ref().is_some_and(|(_, exit)| {
                use crate::host::{Exit, Rerun};
                matches!(
                    exit,
                    Some(Exit::Rerun(Rerun::RoleChanged | Rerun::RoleUnsettled))
                )
            })
    });
    let designated: Vec<u64> = (report.recon.designations.iter())
        .filter(|d| {
            d.shard == shard && d.host != handed.to && d.repair == Repair::Need(Need::Fresh)
        })
        .map(|d| d.host)
        .collect();
    let recovered = designated.iter().any(|&host| {
        let taken = (log.takeovers.iter()).any(|attempt| {
            attempt.shard == shard && attempt.host == host && attempt.refused.is_none()
        });
        taken && full(host)
    });
    vec![
        (true, HANDED_OFF),
        (parked, TARGET_PARKED),
        (!designated.is_empty(), FRESH_DESIGNATED),
        (
            marked(report, shard, handed.to) && recovered,
            DESIGNATED_RECOVERED,
        ),
    ]
}

/// Whether the reconciler's log holds the mark of `host`'s ended attach on `shard`, the write behind which the
/// shard's named standby takes over with no nomination.
pub(super) fn marked(report: &super::Report, shard: u32, host: u64) -> bool {
    use super::reconcile::Reclaim;
    (report.recon.reclaims).contains(&(shard, Reclaim::Release, host))
}

/// What ends the cause of a loss. A loss whose cause ended closes once its GETs drained and a tenure whose host
/// runs serves each lost shard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ends {
    /// A crash or a pause: a serving tenure on a running host ends the loss of its shard.
    Hosts,
    /// A cut that heals at this round.
    Heal(u64),
    /// A cut with no heal: a tenure other than the one the shard held at the cut ends the loss of that shard.
    Takeover,
    /// A crash in a scenario whose reconcilers run that took no served shard, a crash of standbys alone: a settle
    /// sample taken after the crash's round that finds every shard serving with a standby or carrying a blocker ends
    /// it, so its watch covers the repair.
    Repair,
}

impl Ends {
    /// Whether the cause ended by `round`. `moved` tells whether a tenure other than the held one serves each
    /// lost shard, and `repaired` whether a settled sample followed the loss's round.
    pub(super) fn reached(self, round: u64, moved: bool, repaired: bool) -> bool {
        match self {
            Self::Hosts => true,
            Self::Heal(at) => round >= at,
            Self::Takeover => moved,
            Self::Repair => repaired,
        }
    }
}

pub(super) struct Loss {
    /// The loss's id, which its drawn GETs carry and its releases name.
    pub(super) id: usize,
    round: u64,
    ends: Ends,
    lost: Vec<usize>,
    /// The tenure each lost cell served when the loss began, in `lost` order.
    held: Vec<Option<Tenure>>,
    pub(super) episode: super::Episode,
    refusing: bool,
}

/// The fleet treats `Unavailable` and `Absent` as a missing host record, and `Regression` too when the run's profile
/// admits the store's kill arms (`kill`); any other error stops the run.
fn viewed<R>(
    member: usize,
    read: Result<crate::storage::store::Read<R>, crate::storage::store::StoreError>,
    kill: bool,
) -> Option<crate::storage::store::Read<R>> {
    use crate::storage::store::StoreError;
    match read {
        Ok(read) => Some(read),
        Err(StoreError::Unavailable | StoreError::Absent) => None,
        Err(StoreError::Regression(_)) if kill => None,
        Err(error) => panic!("a record view read of host {member}: {error:?}"),
    }
}

impl<'c> Fleet<'c> {
    pub(super) fn client(&self, member: usize) -> Client<Faulted<Shared>, MemLog> {
        let faulted = Faulted {
            inner: self.store.clone(),
            actor: member as u32,
            faults: self.faults.store.clone(),
        };
        Client::open(faulted, self.hosts[member].log.clone()).expect("a host's store client")
    }

    pub(super) fn detector_now(&self) -> u64 {
        self.round * H
    }

    fn witness_read(&self, member: usize, received: u64) -> u64 {
        (self.detector_now() + self.agent_phase(member))
            .saturating_sub(H)
            .max(received)
    }

    /// Reads the shard record of every cell of host `member`'s zone into the host's record views. A host reads them
    /// at its boot, at its resume and, in a scenario that states a reread period ([`Scenario::reread`]), at each
    /// round the period names, and at no other time. The reads model the host agent's sync of its zone's records,
    /// which every returning host makes whatever recovery is open. [`Fleet::read_record`] counts each as a record
    /// view: `Fleet::hosts_requests` subtracts them, and the untouched-shard rule (`oracles::STORE_REQUEST`) holds a
    /// watched shard to the requests left.
    pub(super) fn read_records(&mut self, member: usize) {
        let zone = self.topology.members[member].zone;
        let shards: Vec<usize> = (0..self.cells.len())
            .filter(|&at| self.cells[at].placement.zone == zone)
            .collect();
        for at in shards {
            self.read_record(member, at);
        }
    }

    pub(super) fn sync(&mut self, member: usize) {
        self.hosts[member].resync = true;
    }

    fn reread_period(&self) -> Option<u64> {
        self.config.scenario.reread().or(self.reread)
    }

    /// When `reread_due` returns `true`, `agent_turn` rereads `member`'s zone records before collecting statuses.
    fn reread_due(&self, member: usize) -> bool {
        let since = self.round - self.host_start;
        let due = (self.reread_period()).is_some_and(|period| since.is_multiple_of(period));
        due && self.hosts[member].up == Up::Running
    }

    fn host_directory(&self, zone: Zone) -> Directory<HostProjection> {
        let hosts: Vec<HostEntry> = (self.topology.members.iter())
            .filter(|of| of.zone == zone)
            .map(|of| HostEntry {
                host: of.host,
                instance: of.instance,
                placement: Placement {
                    zone,
                    partition: of.partition,
                    color: Color(of.partition.0 as u16),
                },
                state: DirectoryState::Active,
            })
            .collect();
        let keys = (hosts.iter())
            .flat_map(|entry| {
                let key = host_key(entry.host);
                [
                    (entry.host, DerivedKey::Heartbeat(BeatKey::derive(&key))),
                    (entry.host, DerivedKey::Probe(ProbeKey::derive(&key))),
                ]
            })
            .collect();
        let listing = Listing {
            version: 1,
            zone,
            zone_hold: false,
            host_roles_max: self.config.shape.roles_max,
            hosts,
            shards: Vec::new(),
            disks: Vec::new(),
        };
        Directory::new(listing, keys).expect("the fleet's host directory")
    }

    /// The build every agent's reports carry: in a scenario whose duties take planned requests, the wave's digest
    /// ([`super::waves::DIGEST`]), which the gate grades a restart by.
    fn agent_build(&self) -> BuildIdentity {
        match self.config.scenario.plans() {
            true => BuildIdentity {
                digest: Some(super::waves::DIGEST),
                ..AGENT_BUILD
            },
            false => AGENT_BUILD,
        }
    }

    /// Boots `member`'s host with a new agent. That agent kept no nomination, so the witnesses the host's earlier
    /// agent addressed its standby processes ([`Fleet::witnessed`]) are dropped: [`Fleet::unsent`] reads the running
    /// agent's alone.
    pub(super) fn boot_host(&mut self, member: usize) {
        let keys = Keys::of(&host_key(self.topology.members[member].host));
        let build = self.agent_build();
        let reread = self.reread_period();
        let host = &mut self.hosts[member];
        host.boot += 1;
        host.up = Up::Running;
        host.inbox.clear();
        host.probes.clear();
        host.held_volumes.clear();
        host.slot = None;
        let period = NonZeroU64::new(REPORT_ROUNDS * ROUND_US).expect("a report period");
        let writer =
            report::tests::writer_for(host.host, &host_key(host.host), host.nonce(), period);
        let booted_at_us = u64::from(host.boot) * 1_000_000;
        let bounds = WatchBounds {
            sync: reread.map(|rounds| SyncBounds {
                period: rounds * ROUND_US,
                late: H / 2,
            }),
            ..watch_bounds()
        };
        let agent = Agent::new(
            (&HostGate::qualified(), &Source::INITIAL),
            (host.host, host.nonce(), booted_at_us),
            bounds,
            keys,
            (writer, build, None),
        );
        let mut agent = agent.expect("the fleet's agent bounds");
        if let Some(grace) = self.grace_us.or_else(super::ended::grace) {
            agent.set_restart_grace(grace);
        }
        if matches!(self.config.scenario, Scenario::HandoffWave { .. }) {
            agent.set_stale(super::waves::STALE_ROUNDS * ROUND_US);
        }
        let host = &mut self.hosts[member];
        host.agent = Some(agent);
        // A boot behind the first is a return: the stop ended the host's supervisors with its processes.
        let returned = host.boot > 1;
        if returned {
            self.reset_supervisors(member);
        }
        self.witnessed.retain(|&(of, _), _| of != member);
        self.restart_boot(member);
        self.list_instance(member, InstanceState::Running);
        self.read_records(member);
        self.sync(member);
    }

    pub(super) fn start_hosts(&mut self) {
        self.hosts = (self.topology.members.iter().enumerate())
            .map(|(member, of)| HostActor {
                member,
                host: of.host,
                up: Up::Down,
                stopped: self.round,
                boot: 0,
                agent: None,
                records: Vec::new(),
                resync: false,
                unread: false,
                inbox: Vec::new(),
                probes: Vec::new(),
                watch: None,
                watched: Vec::new(),
                held_volumes: Vec::new(),
                slot: None,
                log: MemLog::default(),
            })
            .collect();
        let probe_key = |host: Host| ProbeKey::derive(&host_key(host)).keyed();
        self.probe_keys = (self.topology.members.iter())
            .map(|of| (of.host.get(), probe_key(of.host)))
            .collect();
        self.beat_keys = (self.topology.members.iter())
            .map(|of| (of.host.get(), BeatKey::derive(&host_key(of.host))))
            .collect();
        self.directories = (1..=self.config.shape.zones)
            .map(|zone| (zone, self.host_directory(Zone(zone))))
            .collect();
        if self.config.scenario.repairs() {
            self.seed_census();
            let zones: Vec<Zone> = (1..=self.config.shape.zones).map(Zone).collect();
            self.zones = (zones.iter())
                .map(|&zone| super::reconcile::zone_double(self, zone))
                .collect();
            self.zone_requests = vec![[0; 3]; self.zones.len()];
            let roster = super::roster::Roster::of(self.config);
            self.reconcilers = (roster.entries().iter().enumerate())
                .map(|(index, entry)| {
                    ReconcilerActor::new(index, Zone(entry.zone), entry.cap.into())
                })
                .collect();
            self.planted |= self.config.planted(Plant::WideCap);
            // `ReconcilerReadUnaimed` removed the aimed read a running reconciler would have served.
            self.planted |= self.config.script().1 && !self.reconcilers.is_empty();
        }
        // `NoCrashEpisode` and `FaultUnarmed` took an episode out of the scenario's script, which the fleet plays
        // unless a test replaced it (`AlarmLog::scripted`): the plant took nothing out of a replacement.
        let scenario = self.config.scenario;
        let unarmed =
            self.config.planted(Plant::NoCrashEpisode) || self.config.planted(Plant::FaultUnarmed);
        let cut = scenario.episodes(true).len() < scenario.episodes(false).len();
        self.planted |= unarmed && cut && !self.alarms.scripted;
        for member in 0..self.hosts.len() {
            self.boot_host(member);
        }
        self.host_start = self.round;
        for actor in &mut self.reconcilers {
            actor.started = self.round;
        }
    }

    /// The fleet carries each agent's messages right after its turn, so a member later in the order reads a zero-delay
    /// message in the round it was sent.
    pub(super) fn host_round(&mut self, live: &mut Live<'_>) {
        let t = self.detector_now();
        let since = self.round - self.host_start;
        self.faults.store.borrow_mut().set_now(since);
        let running: Vec<usize> = (0..self.hosts.len())
            .filter(|&member| self.hosts[member].up == Up::Running)
            .collect();
        for &member in &running {
            let (heartbeats, probes) = self.agent_turn(live, member, t + self.agent_phase(member));
            self.carry(member, heartbeats, probes);
        }
        if self.faults.links.delaying() {
            self.cycles.delay.rounds += 1;
            let fired = (self.faults.episodes.iter().zip(&self.faults.fired))
                .filter(|(episode, fired)| {
                    matches!(episode.action, Action::Delay(..)) && fired.is_some()
                })
                .count();
            let held = &mut self.cycles.delay.held;
            held.resize(held.len().max(fired), 0);
            if let Some(rounds) = fired.checked_sub(1).and_then(|last| held.get_mut(last)) {
                *rounds += 1;
            }
        }
    }

    /// `agent_phase` staggers turns in member order and returns `member`'s offset from the round start.
    pub(super) fn agent_phase(&self, member: usize) -> u64 {
        member as u64 * H / self.hosts.len().max(1) as u64
    }

    /// The inbox uses the current round for zero-delay messages, even when `receiver` has already turned. For
    /// positive `delay`, an earlier `receiver` adds one round to the arrival round.
    fn arrival(&self, member: usize, receiver: usize, delay: u64) -> u64 {
        let turned = receiver < member;
        self.round + delay + u64::from(turned && delay > 0)
    }

    /// One turn of `member`'s agent over its process statuses, the messages due at this round and, after a resync,
    /// its records. The turn's witnesses join the standby processes' inboxes and its report goes to the reader and
    /// the zone double; the heartbeats and probe messages it sealed return to [`Fleet::host_round`].
    fn agent_turn(&mut self, live: &mut Live<'_>, member: usize, t: u64) -> Outgoing {
        if self.reread_due(member) {
            self.read_records(member);
            self.sync(member);
        }
        let statuses = self.statuses(live, member, t);
        let unread = std::mem::take(&mut self.hosts[member].unread);
        let whole = !unread || self.reread_period().is_none() || self.hands_last_read;
        let resync = std::mem::take(&mut self.hosts[member].resync) && whole;
        let zone = self.topology.members[member].zone;
        let headroom = self.headroom(live, member);
        let over_limit = !self.planted && self.config.planted_at(Plant::SampleOverLimit, member);
        let round = self.round;
        let since = round - self.host_start;
        let probe_keys = &self.probe_keys;
        let directory = &self.directories[&zone.0];
        let host = &mut self.hosts[member];
        let own = host.host;
        let (heartbeats, later): (Vec<_>, Vec<_>) =
            (host.inbox.drain(..)).partition(|(arrives, _)| *arrives <= round);
        host.inbox = later;
        let (probes, later): (Vec<_>, Vec<_>) =
            (host.probes.drain(..)).partition(|(arrives, _)| *arrives <= round);
        host.probes = later;
        let alive = (probes.iter())
            .filter(|(_, bytes)| {
                let opened =
                    probe::open(bytes, own, |sender| probe_keys.get(&sender.get()).copied());
                matches!(
                    opened,
                    Ok((
                        _,
                        _,
                        Message::Reply {
                            reading: Reading::Alive,
                            ..
                        }
                    ))
                )
            })
            .count();
        let heartbeat_bytes: Vec<&[u8]> = heartbeats.iter().map(|(_, b)| b.as_slice()).collect();
        let probe_bytes: Vec<&[u8]> = probes.iter().map(|(_, b)| b.as_slice()).collect();
        let sync = resync.then_some(Synced {
            records: &host.records,
            directory,
        });
        // The report codec carries a known gauge only at or below its limit, so the writer refuses a due report
        // of the planted sample.
        let sample = HostSample {
            headroom,
            recovery_io: match over_limit {
                true => Gauge::Known {
                    used: 2,
                    limit: NonZeroU64::MIN,
                },
                false => Gauge::Unavailable,
            },
        };
        let inputs = AgentInputs {
            statuses: &statuses,
            other_version_statuses: 0,
            unstarted_owners: None,
            heartbeats: &heartbeat_bytes,
            probes: &probe_bytes,
            sync,
            clock: Clock::Trusted { sampled_at: t },
            wall_us: t,
            host: sample,
            unread: &[],
            attempts: &[],
        };
        // A case's watch reads the slice this turn hands the agent, at the hand itself: each status of the
        // watched volume, in the slice's order, with the round. A status a case builds through
        // `Fleet::statuses` and hands to no agent is no receipt.
        if let Some(volume) = host.watch {
            let of = inputs
                .statuses
                .iter()
                .filter(|status| status.volume == volume);
            let seen: Vec<_> = of.map(|status| (since, *status)).collect();
            host.watched.extend(seen);
        }
        let agent = host.agent.as_mut().expect("a running host's agent");
        let published = agent.watch().census().nominations;
        let out = agent.turn(t, inputs);
        let healthy = agent.healthy(t);
        let watch = agent.watch();
        let own_host = self.topology.members[member].host.get();
        let gray: Vec<u64> = (self.topology.members.iter())
            .filter(|peer| {
                matches!(
                    watch.liveness(peer.host),
                    Some(crate::failover::detect::Liveness::Dead(suspicion))
                        if suspicion.failure.needs_second_class()
                )
            })
            .map(|peer| peer.host.get())
            .collect();
        self.log.gray_readings += u32::from(!gray.is_empty());
        self.log
            .gray
            .extend(gray.into_iter().map(|peer| (own_host, peer)));
        let nominated = watch.census().nominations.saturating_sub(published);
        if nominated > 0 {
            let shards = watch.published().iter().map(|made| made.shard.get());
            super::ended::nominated(self.round - self.host_start, shards);
        }
        super::topology::log_detector(|| super::topology::DetectorRow {
            round: since,
            host: own_host,
            census: watch.census(),
            demand: out.repair.is_some(),
            tracks: (self.topology.members.iter())
                .filter_map(|peer| {
                    let dead = matches!(
                        watch.liveness(peer.host)?,
                        crate::failover::detect::Liveness::Dead(_)
                    );
                    Some((peer.host.get(), dead))
                })
                .collect(),
        });
        if !healthy {
            let served = |shard| {
                statuses.iter().any(|status: &LinkStatus| {
                    status.shard == shard
                        && status.tenure.is_some()
                        && status.phase != OwnerPhase::Standby
                })
            };
            for cell in self.cells.iter().filter(|cell| cell.holder == member) {
                if !served(cell.placement.shard) {
                    self.log.exempt.insert(cell.placement.shard.get());
                }
            }
        }
        let (mut sender_refused, mut reply_refused) = (0_usize, false);
        for refusal in &out.refused {
            match refusal {
                WatchRefusal::Stale => {
                    self.log.stale_replies += 1;
                    reply_refused = true;
                }
                WatchRefusal::Prober => {
                    self.log.refused += 1;
                    reply_refused = true;
                }
                WatchRefusal::Beat(BeatError::Sender) => sender_refused += 1,
                _ => self.log.refused += 1,
            }
        }
        // An authenticated heartbeat from a placed peer whose roles the receiver's records omit is refused `Sender`
        // at the detector's row lookup; every other `Sender` refusal counts against the run. The heartbeats are
        // authenticated again here only on a turn that refused a sender.
        if sender_refused > 0 {
            let peers: Vec<Host> = (self.topology.members.iter())
                .filter(|of| of.zone == zone && of.host != own)
                .map(|of| of.host)
                .collect();
            let beat_keys = &self.beat_keys;
            let watch = self.hosts[member]
                .agent
                .as_ref()
                .expect("a running host's agent")
                .watch();
            let untracked = (heartbeats.iter())
                .filter_map(|(_, bytes)| {
                    let key = |field: Host| peers.contains(&field).then(|| beat_keys[&field.get()]);
                    beat::decode(bytes, own, key)
                        .ok()
                        .map(|(header, _)| header.host)
                })
                .filter(|sender| watch.liveness(*sender).is_none())
                .count();
            self.log.refused += count_u32(sender_refused.saturating_sub(untracked));
        }
        for refusal in &out.probes_refused {
            match refusal {
                ProbeError::Unrequested => {
                    self.log.unmatched_probes += 1;
                    reply_refused = true;
                }
                ProbeError::Untracked => self.log.unmatched_probes += 1,
                _ => self.log.refused += 1,
            }
        }
        // The outputs list refusals without their messages, so a turn that refused a probe reply credits no veto.
        if !reply_refused {
            self.log.vetoes += count_u32(alive);
        }
        self.log.refused += u32::from(out.seal_refused.is_some());
        self.alarms.unsealable += u32::from(out.seal_refused.is_some());
        self.planted |= over_limit && out.seal_refused.is_some();
        self.log.repair_demands += u32::from(out.repair.is_some());
        if nominated > 0 {
            let nominated = u32::try_from(nominated).unwrap_or(u32::MAX);
            self.log.nominations = self.log.nominations.saturating_add(nominated);
            let round = self.round - self.host_start;
            let firings = self.faults.firings.len();
            self.log.published.push((round, firings, nominated));
            self.recon.first_nomination.get_or_insert(round);
        }
        let crate::host::agent::Outputs {
            heartbeats,
            probes,
            messages,
            report,
            ..
        } = out;
        let report = report.map(|bytes| self.unrecorded(member, bytes));
        for (volume, message) in messages {
            let Inbound::Nominate(witness) = message else {
                continue;
            };
            self.log.addressed += 1;
            let round = self.round - self.host_start;
            let row = (round, own_host, witness.shard.get(), witness.target);
            self.log.addressed_witnesses.push(row);
            self.witness(member, witness.shard.get(), witness.target);
            self.deliver(member, volume, witness, t);
        }
        if let Some(bytes) = report {
            let at_us = self.round * ROUND_US;
            (self.alarms).receive(super::alarms::Source::Report, at_us, &bytes);
            let key = |host: Host| Some(report::ReportKey::derive(&host_key(host)));
            let read = self.reader.accept(&bytes, key);
            match &read {
                Ok(accepted) => {
                    self.log.reports += 1;
                    let h = accepted.host.headroom;
                    let gauges = [h.attachments, h.workers, h.recovery];
                    let host = self.hosts[member].host.get();
                    self.sealed_headroom(live, member, gauges);
                    let held: Vec<&report::VolumeEntry> = (accepted.entries.iter())
                        .filter(|entry| entry.phase == Some(OwnerPhase::Held))
                        .collect();
                    let volumes = held
                        .iter()
                        .map(|entry| (entry.shard.get(), entry.volume))
                        .collect();
                    let before = std::mem::replace(&mut self.hosts[member].held_volumes, volumes);
                    for entry in held
                        .into_iter()
                        .filter(|entry| !before.contains(&(entry.shard.get(), entry.volume)))
                    {
                        let round = self.round - self.host_start;
                        self.log.held.push((round, host, entry.shard.get()));
                        self.log.held_volume.push(entry.volume);
                        let r = entry.recovery;
                        self.log
                            .held_recovery
                            .push((r.kind, r.outcome, r.check, r.next, r.store));
                    }
                    for entry in &accepted.entries {
                        let store = SealedStore {
                            round: self.round - self.host_start,
                            host,
                            shard: entry.shard.get(),
                            watermark: entry.watermark,
                            unknown: entry.store.unknown,
                        };
                        let last = self.log.sealed_stores(host, store.shard).last();
                        let changed = |last: &SealedStore| {
                            (last.watermark, last.unknown) != (store.watermark, store.unknown)
                        };
                        if last.is_none_or(changed) {
                            self.log.stores.push(store);
                        }
                    }
                }
                Err(_) => self.log.refused += 1,
            }
            // A forged report reaches the zone loop with its tag's last byte flipped; under `ForgeUndelivered` it does
            // not reach the loop, which keeps the host's earlier report.
            let forged = (self.forging.iter()).position(|&of| of == member);
            let mut bytes = self.sealed_for(own, bytes, read.as_ref().ok());
            let mut delivered = !self.cut_off(member);
            if let Some(index) = forged {
                self.forging.swap_remove(index);
                // The plant changes the run only where a zone double would take the altered report.
                let undelivered = self.config.planted_at(Plant::ForgeUndelivered, member);
                self.planted |= undelivered && self.double(zone).is_some();
                delivered &= !undelivered;
                if let Some(last) = bytes.last_mut() {
                    *last ^= 1;
                }
            }
            let reached = match self.double(zone).filter(|_| delivered) {
                Some(zone) => {
                    zone.reports.insert(own, bytes);
                    true
                }
                None => false,
            };
            self.log.forged += u32::from(reached && forged.is_some());
        }
        (heartbeats, probes)
    }

    /// Puts `witness` into the inbox of `member`'s standby process of `volume`. As a link's inbox does, the inbox
    /// keeps one witness: a queued one that expires no later is replaced.
    pub(super) fn deliver(
        &mut self,
        member: usize,
        volume: VolumeId,
        witness: Revalidated,
        at: u64,
    ) {
        let queued =
            (self.nominated.iter_mut()).find(|(of, on, ..)| (*of, *on) == (member, volume));
        match queued {
            Some(queued) if queued.2.until_us <= witness.until_us => {
                (queued.2, queued.3) = (witness, at)
            }
            Some(_) => {}
            None => self.nominated.push_back((member, volume, witness, at)),
        }
    }

    /// Whether `member`'s standby process of `volume` reads a witness for `shard`: the host runs and its records
    /// name it standby of `shard` on `volume`.
    pub(super) fn addressed(
        &self,
        member: usize,
        volume: VolumeId,
        shard: crate::net::ownership::Shard,
    ) -> bool {
        let host = &self.hosts[member];
        let named = (host.records.iter()).any(|record| {
            (record.shard, record.active, record.standby) == (shard, volume, Some(host.host))
        });
        host.up == Up::Running && named
    }

    /// `member`'s headroom by `Headroom::of` over the inputs the host's sampler reads at this turn. The procfs gauges
    /// `ram` and `cpu_load` read unavailable so a run stays deterministic and independent of the machine it runs on;
    /// `iops` and `bandwidth` read unavailable because the fleet supplies no device sample and no provisioned rate.
    ///
    /// - attachments: one bind mapping per volume the host serves and, exclusive of those, each other volume attached
    ///   to the host's instance ([`Fleet::attached_unbound`]), of [`ATTACH_SLOTS`];
    /// - workers: the shards whose record the host last read names it owner or standby, each counted once, of the
    ///   directory's `host_roles_max`;
    /// - recovery: the volumes whose recovery holds a slot, of one slot: each cell whose restart or takeover on the
    ///   host holds with a next step of hold or restart (the holds of [`Fleet::holds`], counted by
    ///   [`report::recovering`]), and
    ///   the cells whose load runs on the host from its bring-up until its client session is active (`Fleet::rises`,
    ///   and `Fleet::recovering` for the synchronous bring-up before the hosts start). A held cell the host serves
    ///   is no hold, so the load and the holds never name one volume twice.
    pub(super) fn headroom(&self, live: &Live<'_>, member: usize) -> report::Headroom {
        let host = self.hosts[member].host;
        let serves = |at: usize| self.cells[at].holder == member && live[at].is_some();
        let mappings: Vec<crate::bind::Mappings> = (0..self.cells.len())
            .filter(|&at| serves(at))
            .map(|at| {
                let mut mapping = crate::bind::mappings_tests::sample(None);
                let nvme = mapping.nvme.as_mut().expect("the sample's NVMe binding");
                nvme.volume = self.cells[at].placement.volume.as_str().to_owned();
                mapping
            })
            .collect();
        let records = &self.hosts[member].records;
        let roles = (records.iter())
            .filter(|record| record.owner == host || record.standby == Some(host))
            .count() as u64;
        let active = |serving: &super::Serving<'_>| serving.client.state() == SessionState::Active;
        let loads = |at: usize| {
            self.cells[at].holder == member && live[at].as_ref().is_some_and(|s| !active(s))
        };
        let rising = self.rises.iter().map(|rise| rise.at);
        let loading = (self.recovering.into_iter())
            .chain(rising)
            .filter(|&at| loads(at));
        let loading = loading.count() as u64;
        let held: Vec<report::RecoveryStatus> = (self.holds(live, member))
            .map(|(_, held)| held.status())
            .collect();
        let recovering = report::recovering(held.iter().map(|status| Some((status, false))))
            .map(|holds| holds.saturating_add(loading));
        let inputs = report::HeadroomInputs {
            attached: report::attached(
                mappings.iter().map(Some),
                self.attached_unbound(member, live),
            ),
            attachment_slots: NonZeroU64::new(ATTACH_SLOTS),
            roles: Some(roles),
            host_roles_max: NonZeroU64::new(u64::from(self.config.shape.roles_max)),
            recovering,
            recovery_slots: NonZeroU64::new(1),
            ..report::HeadroomInputs::UNAVAILABLE
        };
        report::Headroom::of(Gauge::Unavailable, Gauge::Unavailable, &inputs)
    }

    /// The volumes attached to `member`'s instance that it serves through no bound tenure. In a reconciler scenario
    /// they are the zone double's attachment listings that name the instance, outside the volumes the host serves; a
    /// volume the zone double does not list is not attached, and the read stops on a missing double of the member's
    /// zone. A host scenario attaches no volume after seeding, so its count is the seeded attaches of the cells the
    /// host does not serve.
    pub(super) fn attached_unbound(&self, member: usize, live: &Live<'_>) -> Option<u64> {
        let of = self.topology.members[member];
        let served: Vec<crate::failover::records::VolumeId> = (0..self.cells.len())
            .filter(|&at| self.cells[at].holder == member && live[at].is_some())
            .map(|at| self.cells[at].placement.volume)
            .collect();
        if !self.repairs() {
            let unbound = (self.cells.iter())
                .filter(|cell| !served.contains(&cell.placement.volume))
                .filter(|cell| cell.attached().contains(&member));
            return Some(unbound.count() as u64);
        }
        let double = &self.zones[self.double_at(of.zone)];
        let unbound = (double.volumes.iter())
            .filter(|listed| !served.contains(&listed.volume))
            .filter(|listed| {
                listed
                    .attachments
                    .iter()
                    .any(|id| id == of.instance.as_str())
            });
        Some(unbound.count() as u64)
    }

    /// Carries `member`'s heartbeats and probe messages to the running hosts the links let them reach, each arriving
    /// at [`Fleet::arrival`], and counts each probe request one prober answered ALIVE and another
    /// DEAD as contested.
    fn carry(
        &mut self,
        member: usize,
        heartbeats: Vec<(Host, Vec<u8>)>,
        probes: Vec<(Host, [u8; probe::LEN])>,
    ) {
        let receiver_of = |fleet: &Self, host: Host| {
            let receiver = fleet.member_of(host)?;
            let up = fleet.hosts[receiver].up == Up::Running;
            (up && fleet.faults.links.reaches(member, receiver)).then_some(receiver)
        };
        for (to, bytes) in heartbeats {
            if let Some(receiver) = receiver_of(self, to) {
                let delay = self.faults.links.delay(member, receiver);
                self.cycles.delay.messages += u32::from(delay > 0);
                let arrives = self.arrival(member, receiver, delay);
                self.hosts[receiver].inbox.push((arrives, bytes));
            }
        }
        for (to, bytes) in probes {
            let Some(receiver) = receiver_of(self, to) else {
                continue;
            };
            let keys = &self.probe_keys;
            let opened = probe::open(&bytes, to, |host| keys.get(&host.get()).copied());
            if let Ok((_, _, Message::Reply { request, reading })) = opened {
                let seen = self
                    .readings
                    .entry((to.get(), request.suspect.get(), request.issued));
                let held = seen.or_insert((false, false));
                let before = held.0 && held.1;
                match reading {
                    Reading::Alive => held.0 = true,
                    Reading::Dead(_) => held.1 = true,
                    Reading::Unknown => {}
                }
                self.log.contested += u32::from(!before && held.0 && held.1);
            }
            let delay = self.faults.links.delay(member, receiver);
            self.cycles.delay.messages += u32::from(delay > 0);
            let arrives = self.arrival(member, receiver, delay);
            self.hosts[receiver].probes.push((arrives, bytes));
        }
    }

    /// The statuses `member`'s agent receives this turn. The fleet makes one a volume for the host's processes,
    /// which they publish this round:
    ///
    /// - each tenure that runs on the host, a deposed one included, with its authority's phase, tenure and ages and
    ///   its report entry, as the serving duties publish it;
    /// - each restart or takeover of the host that holds ([`Fleet::holds`]), with the status `host::held_status`
    ///   builds for the hold, if any;
    /// - each retired serving tenure's parked process (`Fleet::park_retired`), with the tenure's last status as
    ///   `Parked`, its entry and flip flag kept, on a volume no tenure or hold of the host publishes;
    /// - a standby wait, for each shard the host waits on as standby and does not hold, on a volume no other process
    ///   of the host publishes ([`Cell::waiting`](super::Cell) names the waiting process and its target): the status
    ///   this host's production wait last published to its period's status cell (`Cell::published`, one entry per
    ///   host), its report entry included, with this process's run, when that status carries the waiting target; and
    ///   otherwise an entryless `Standby` at the waiting target. The entryless form stands between an incarnation's
    ///   role read ([`Fleet::publish_role`]) and its first view period: a view period of [`Fleet::standby_waits`] or a
    ///   witness-bearing period of [`Fleet::take_over`] that ended `Exit::Stopped` and whose role read named the host
    ///   standby published that read's status, which [`Fleet::publish_read`] checks for those two callers
    ///   (`HostLog::unpublished_waits`). A view period of [`Fleet::unnamed_waits`] does not pass through that check;
    ///
    /// Each status of a run that carries no exit label of its own takes the label its run's start carried, the
    /// exit label of the run ahead of it, `Held` as every other ([`Fleet::behind`]); a held and a parked status
    /// keep the label of their own exit. A final status a supervisor handed over that the host's agent has not
    /// taken ([`Fleet::handed_over`]) is the volume's one status of the turn: it stands for the volume where no
    /// process of it published this turn under a newer run, and under the planted early start it replaces the
    /// status its successor built, behind the successor's `Starting` status where its `begin` published one.
    ///
    /// Beside the statuses the fleet makes, the agent receives each status the incarnations of the host's
    /// processes published to their volumes' cells since its last turn ([`Fleet::announced`]), but one that still
    /// waits in its cell where the fleet made a status of the volume this turn under a newer run, a deposed
    /// tenure's sample apart: a `Starting`
    /// status the link side took inside its incarnation's `begin`, the held status of a restart held behind its
    /// bump, and the held final status of a bring-up that ended short of `Live`. A turn can so hold several
    /// statuses of one volume, in the order the volume published them: the incarnation's ahead of the first
    /// status the fleet made for the volume this turn under the incarnation's run or a newer one, each a later
    /// publication, and ahead of the last status the fleet made for the volume where it made none under such a
    /// run; and at the end of the volume's statuses if the fleet produced no status for that volume this turn.
    pub(super) fn statuses(&mut self, live: &Live<'_>, member: usize, t: u64) -> Vec<LinkStatus> {
        // The flat-progress plant freezes the counters of each tenure status the host publishes, with one command
        // pending, from its first turn.
        let flat = self.config.planted_at(Plant::FlatProgress, member);
        let cells = self.cells.len();
        let mut statuses: Vec<LinkStatus> = Vec::new();
        // The shard and tenure of each sample of a deposed tenure: the take of the incarnations' statuses reads
        // such a sample as no later publication of its volume.
        let mut deposed = Vec::new();
        for (slot, serving) in live.iter().enumerate() {
            let (at, runs_on) = match slot.checked_sub(cells) {
                None => (slot, self.cells[slot].holder),
                Some(index) => self.deposed[index],
            };
            let Some(serving) = serving.as_ref().filter(|_| runs_on == member) else {
                continue;
            };
            let short = matches!(serving.risen, Some(crate::host::serve::Rising::Short(_)));
            if serving.rising.is_some() || short {
                continue;
            }
            let status = self.serving_status(serving, (at, member), t, flat);
            if slot >= cells {
                deposed.push((status.shard, status.tenure));
            }
            statuses.push(status);
            self.planted |= flat;
        }
        let holds: Vec<(usize, super::volumes::Held)> = self.holds(live, member).collect();
        // The duplicate-status checks below treat each volume in `holding` as already published.
        let holding: Vec<VolumeId> = (holds.iter())
            .map(|&(at, _)| self.cells[at].placement.volume)
            .collect();
        for (at, held) in holds {
            let handed = &mut self.cells[at].handed;
            if handed.contains(&(member, held)) {
                continue;
            }
            handed.retain(|(of, _)| *of != member);
            handed.push((member, held));
            let placement = &self.cells[at].placement;
            let (shard, volume) = (placement.shard, placement.volume);
            let recovery = held.status();
            let of = self.topology.members[member];
            let holder = crate::failover::takeover::tests::holder_on(volume, of.host, of.instance);
            let exit = crate::host::Exit::Held {
                recovery: held.target.expect("the target `Fleet::held` records"),
            };
            let key = (&holder, shard, self.run_or_start(member, at));
            statuses.extend(crate::host::held_status(
                key,
                &exit,
                &recovery,
                held.started_us,
            ));
        }
        // A retired serving tenure's parked process publishes its last status as parked, with its entry and flip flag.
        for parked in self.parks.iter().filter(|parked| parked.member == member) {
            let Some(last) = parked.last.filter(|_| !self.park_unpublished) else {
                continue;
            };
            let exit = &self.log.parks[parked.entry].exit;
            let published = statuses.iter().any(|status| status.volume == last.volume);
            if !published && !holding.contains(&last.volume) {
                statuses.push(last.parked(exit));
                self.log.parks[parked.entry].published += 1;
            }
        }
        let mut published = false;
        let restarts =
            |parked: &&super::handoff::Parked| parked.member == member && parked.last.is_none();
        for parked in self.parks.iter().filter(restarts) {
            let cell = &self.cells[parked.at];
            let (shard, volume) = (cell.placement.shard, cell.placement.volume);
            let silent = self.park_unpublished || super::ended::silent();
            if let Some(status) = parked.refused.filter(|_| !silent)
                && !statuses.iter().any(|built| built.volume == status.volume)
                && !holding.contains(&status.volume)
            {
                statuses.push(super::ended::dropped(parked.at, self.round, status));
                self.log.parks[parked.entry].published += 1;
            }
            if self.config.planted_at(Plant::ParkedWithdraws, parked.at) {
                let pid = self.run_or_start(member, parked.at);
                statuses.push(LinkStatus::idle(shard, volume, pid, OwnerPhase::Withdrawn));
                published = true;
            }
            if !self.config.planted_at(Plant::ParkedPublishes, parked.at) {
                continue;
            }
            let entry = report::VolumeEntry {
                shard,
                phase: Some(report::Phase::Held),
                ..report::tests::bare(volume.as_str(), report::RecordedRole::Owner)
            };
            statuses.push(LinkStatus {
                entry: Some(entry),
                ended: Some(report::Ended::Held),
                ..LinkStatus::idle(
                    shard,
                    volume,
                    self.run_or_start(member, parked.at),
                    OwnerPhase::Held,
                )
            });
            published = true;
        }
        self.planted |= published;
        // Each standby process publishes `Standby` from its own wait, by the rule this function's documentation states.
        for at in 0..cells {
            let Some((of, target, volume)) = self.cells[at].waiting else {
                continue;
            };
            let published =
                statuses.iter().any(|status| status.volume == volume) || holding.contains(&volume);
            if of != member || self.cells[at].holder == member || published {
                continue;
            }
            if self.config.planted_at(Plant::WaitUnpublished, at) {
                self.planted = true;
                continue;
            }
            let shard = self.cells[at].placement.shard;
            let host = self.topology.members[member].host;
            let waited = (self.cells[at].published.borrow().iter())
                .find_map(|&(of, status)| (of == host).then_some(status));
            let status = match waited {
                Some(status) if status.target == Some(target) => {
                    let (pid, incarnation) = self.run_or_start(member, at);
                    LinkStatus {
                        pid,
                        incarnation,
                        ..status
                    }
                }
                _ => LinkStatus {
                    target: Some(target),
                    ..LinkStatus::idle(
                        shard,
                        volume,
                        self.run_or_start(member, at),
                        OwnerPhase::Standby,
                    )
                },
            };
            statuses.push(status);
        }
        let roleless = self.roleless.iter().filter(|(_, of)| *of == member);
        let roleless: Vec<usize> = roleless.map(|(at, _)| *at).collect();
        for at in roleless {
            let host = self.topology.members[member].host;
            let waited = (self.cells[at].published.borrow().iter())
                .find_map(|&(of, status)| (of == host).then_some(status));
            let Some(status) = waited else {
                continue;
            };
            let published = statuses.iter().any(|built| built.volume == status.volume);
            if published || holding.contains(&status.volume) {
                continue;
            }
            let (pid, incarnation) = self.run_or_start(member, at);
            statuses.push(LinkStatus {
                pid,
                incarnation,
                ..status
            });
        }
        // Each status of a run carries the exit label its start carried, the label of the run ahead of it; a held
        // and a parked status keep the label of their own exit.
        for status in &mut statuses {
            let at = self.cell_of(status.shard);
            if let (None, Some(at)) = (status.ended, at) {
                status.ended = self.behind(member, at, status.incarnation);
            }
        }
        // A final status a supervisor handed over stands in its volume's cell until this take, which reads one
        // status a volume, the later publication. A child that announced since the hand-over closed emptied the
        // cell. A child that announces nothing left the final status there: a status the fleet built this turn
        // under a newer run of the volume is the later publication and stands, and with none built the agent
        // takes the final status. The planted early start publishes the final status here, behind its
        // successor's status, and it replaces that status.
        for status in self.handed_over(member) {
            let cell = self.cell_of(status.shard);
            let late = cell.is_some_and(|at| self.config.planted_at(Plant::EarlyStart, at));
            let newer = |built: &LinkStatus| {
                built.volume == status.volume && built.incarnation > status.incarnation
            };
            if !late && statuses.iter().any(newer) {
                continue;
            }
            statuses.retain(|built| built.volume != status.volume);
            statuses.push(status);
        }
        // A deposed tenure's sample carries the run its supervisor holds at the sampling, which that run did not
        // publish: the take of the incarnations' statuses reads the turn's other statuses alone as later
        // publications. The hand-over's take above still reads the sample as one.
        let later: Vec<LinkStatus> = (statuses.iter())
            .filter(|built| !deposed.contains(&(built.shard, built.tenure)))
            .copied()
            .collect();
        let announced = self.announced(member, &later);
        let stopped = statuses.len();
        let since = self.round - self.host_start;
        let restarts =
            |parked: &&super::handoff::Parked| parked.member == member && parked.last.is_none();
        for parked in self.parks.iter().filter(restarts) {
            let shard = self.cells[parked.at].placement.shard;
            let pid = self.run_or_start(member, parked.at);
            let parks = |status: &&LinkStatus| {
                status.shard == shard && status.run() == pid && Some(**status) != parked.refused
            };
            if statuses[..stopped].iter().any(|status| parks(&status)) {
                let host = self.topology.members[member].host.get();
                self.log.parked_published.push((since, host, shard.get()));
            }
        }
        let mut built = stopped;
        // Whether the status at each index is one this merge placed, and none the fleet made.
        let mut placed = vec![false; statuses.len()];
        for status in &announced {
            // Each status the fleet built for the volume this turn under the announced status's run or a newer
            // one is a later publication, so the announced status goes ahead of the first of them. A host that
            // holds two tenures of the volume builds two statuses under one run: a place ahead of the last one
            // alone would leave the first ahead of that run's `Starting` status.
            let own = (statuses[..built].iter().zip(&placed)).position(|(of, merged)| {
                !merged && of.volume == status.volume && of.incarnation >= status.incarnation
            });
            let later = own.or_else(|| {
                (statuses.iter().zip(&placed))
                    .rposition(|(of, merged)| !merged && of.volume == status.volume)
            });
            match later {
                Some(at) => {
                    statuses.insert(at, *status);
                    placed.insert(at, true);
                    built += usize::from(at < built);
                }
                None => {
                    statuses.push(*status);
                    placed.push(true);
                }
            }
        }
        statuses
    }

    /// Readers receive the [`Plant::HeldNoRecovery`] version of `member`'s sealed report. Each `Held` entry on the
    /// planted cell's volume takes [`report::Recovery::UNAVAILABLE`] where the entry still encodes. The report keeps
    /// its boot, sequence, stamp, host part and remaining entry fields under a new tag. The agent's statuses,
    /// latches and health bit match the legal run. The run counts as planted once an entry's recovery part changes.
    fn unrecorded(&mut self, member: usize, bytes: Vec<u8>) -> Vec<u8> {
        let planted = |at: &usize| self.config.planted_at(Plant::HeldNoRecovery, *at);
        let Some(at) = (0..self.cells.len()).find(planted) else {
            return bytes;
        };
        let volume = self.cells[at].placement.volume;
        let host = self.topology.members[member].host;
        let key = |host: Host| Some(report::ReportKey::derive(&host_key(host)));
        let Ok(mut sealed) = report::Reader::default().accept(&bytes, key) else {
            return bytes;
        };
        let mut changed = false;
        let held = |entry: &&mut report::VolumeEntry| {
            entry.phase == Some(OwnerPhase::Held) && entry.volume == volume
        };
        for entry in sealed.entries.iter_mut().filter(held) {
            let bare = report::VolumeEntry {
                recovery: report::Recovery::UNAVAILABLE,
                ..*entry
            };
            if bare != *entry && bare.encode().is_ok() {
                *entry = bare;
                changed = true;
            }
        }
        if !changed {
            return bytes;
        }
        self.planted = true;
        let writer = (host, &host_key(host), sealed.writer.boot);
        let slot = (sealed.sequence, sealed.sealed_at_us);
        use crate::failover::report::{ENTRY_LEN, form_tests::sealed_as};
        sealed_as::<ENTRY_LEN>(sealed.schema, writer, &sealed.host, &sealed.entries, slot)
    }

    /// The status `serving`, a tenure of cell `at` on `member`, publishes at `t`: its authority's phase, tenure and
    /// ages and its report entry, as the serving duties publish it. Under the flat-progress plant its counters stay
    /// at zero with one command pending.
    pub(super) fn serving_status(
        &self,
        serving: &super::Serving<'_>,
        (at, member): (usize, usize),
        t: u64,
        flat: bool,
    ) -> LinkStatus {
        use crate::failover::serving::State;
        let count = self.round;
        let owner = &serving.owner;
        let authority = owner.authority_report();
        let phase = match owner.authority_state() {
            State::PreBoundary | State::Recovering => OwnerPhase::Recovering,
            State::Serving => OwnerPhase::Serving,
            State::Withdrawn => OwnerPhase::Withdrawn,
            State::Closed => OwnerPhase::Closing,
        };
        // The serving duties hold the store client's tally and alarm and the listing result; a tenure with no
        // duties holds none.
        let observed =
            (serving.duties.as_ref()).map_or(report::Observed::UNAVAILABLE, |d| d.observed());
        let entry = owner.report_entry_at(authority, t, &observed);
        let placement = &self.cells[at].placement;
        let volume = entry.map_or(placement.volume, |entry| entry.volume);
        LinkStatus {
            tenure: Some(authority.tenure),
            report_age_us: authority.report_age_us,
            read_age_us: authority.freshness_age_us,
            io: if flat { 0 } else { count },
            completions: if flat { 0 } else { count },
            pending: u64::from(flat),
            entry,
            ..LinkStatus::idle(
                placement.shard,
                volume,
                self.run_or_start(member, at),
                phase,
            )
        }
    }

    /// Records the attachments, workers and recovery gauges of a report the fleet accepted from `member`'s host in
    /// this round. [`HostLog::headrooms`] records the host's first gauge triple and each subsequent change.
    /// [`HostLog::held_slots`] records a row for each standing hold on the host's first accepted report of the
    /// boot. On later reports, it records a row for each standing hold whose `since` exceeds the previous accepted
    /// report's round. [`HostActor::slot`] stores the round and recovery gauge of the latest report the fleet
    /// accepted from the host's present boot.
    pub(super) fn sealed_headroom(&mut self, live: &Live<'_>, member: usize, gauges: [Gauge; 3]) {
        let round = self.round - self.host_start;
        let host = self.hosts[member].host.get();
        let last = (self.log.headrooms.iter()).rfind(|(_, of, _)| *of == host);
        if last.is_none_or(|(_, _, before)| *before != gauges) {
            self.log.headrooms.push((round, host, gauges));
        }
        let kept = self.hosts[member].slot.map(|(round, _)| round);
        let holds: Vec<(usize, super::volumes::Held)> = self.holds(live, member).collect();
        let loads = (0..self.cells.len()).filter(|&at| {
            self.cells[at].holder == member
                && (live[at].as_ref())
                    .is_some_and(|serving| serving.client.state() != SessionState::Active)
        });
        let alone = holds.len() == 1 && loads.count() == 0;
        for (at, held) in holds {
            if kept.is_none_or(|kept| kept < held.since) {
                self.log.held_slots.push(HeldSlot {
                    since: held.since,
                    host,
                    shard: self.cells[at].placement.shard.get(),
                    round,
                    gauge: gauges[2],
                    alone,
                });
            }
        }
        self.hosts[member].slot = Some((round, gauges[2]));
    }

    /// Each entry pairs a cell with its restart or takeover hold on `member`. Serving the cell on `member` excludes
    /// it from the set.
    pub(super) fn holds<'a>(
        &'a self,
        live: &'a Live<'_>,
        member: usize,
    ) -> impl Iterator<Item = (usize, super::volumes::Held)> + 'a {
        (0..self.cells.len()).filter_map(move |at| {
            let cell = &self.cells[at];
            let (_, held) = cell.held.iter().find(|(of, _)| *of == member)?;
            let served = cell.holder == member && live[at].is_some();
            (!served).then_some((at, *held))
        })
    }

    pub(super) fn episodes<'w>(
        &mut self,
        live: &mut Live<'w>,
        slots: &mut Slots<'w>,
    ) -> Result<(), Stopped> {
        let since = self.round - self.host_start;
        self.faults.store.borrow_mut().set_now(since);
        let taken = self
            .log
            .takeovers
            .iter()
            .filter(|attempt| attempt.refused.is_none());
        let log = (self.log.nominations, taken.count() as u32);
        let mut faults = std::mem::replace(&mut self.faults, Faults::new(Vec::new(), 0));
        let effects = {
            let fleet: &Fleet<'_> = self;
            faults.fire(since, |trigger: &Trigger| match *trigger {
                Trigger::AtTime(at) => (since >= at && fleet.bounded(at)).then_some(Read::At(at)),
                Trigger::After(pattern @ Pattern::Nominated, n) => {
                    (log.0 >= n).then_some(Read::Count(pattern, log.0))
                }
                Trigger::After(pattern @ Pattern::TakeOver, n) => {
                    (log.1 >= n).then_some(Read::Count(pattern, log.1))
                }
                Trigger::When(predicate) => predicate(fleet).then_some(Read::Held),
            })
        };
        self.faults = faults;
        let mut lost = Vec::new();
        let (mut crashed, mut returned) = (false, false);
        let members = self.hosts.len();
        for effect in effects {
            match effect {
                Effect::Pause(member)
                | Effect::Crash(member)
                | Effect::Return(member)
                | Effect::Resume(member)
                | Effect::EndInstance(member, _)
                    if member >= members =>
                {
                    unreachable!("`Scenario::episodes` scopes every crash and pause to hosts")
                }
                Effect::Register(at) => {
                    let foreign = crate::storage::gate_fixture::foreign();
                    let reservation = &self.cells[at].world.reservation;
                    let cntlid = reservation.borrow().entries.len() as u16 + 1;
                    let entry = crate::failover::fresh::tests::registrant(foreign, cntlid, false);
                    // Every fleet tenure answers Reports from this table (`Fleet::rise`).
                    reservation.borrow_mut().entries.push(entry);
                    self.planted = true;
                }
                Effect::Stall(at) => {
                    self.fail_volume(live, slots, at, super::volumes::Device::Stalled)?
                }
                Effect::LoseVolume(at) => {
                    self.fail_volume(live, slots, at, super::volumes::Device::Lost)?
                }
                Effect::Unstall(at) => self.unstall(at),
                Effect::Impair(at, on) => self.impair(at, on),
                Effect::DeviceError(at, Some(until)) => {
                    let until = until.saturating_add(self.host_start);
                    self.cells[at].erroring.push(until);
                }
                Effect::DeviceError(at, None) => {
                    let round = self.round;
                    self.cells[at].erroring.retain(|&until| round < until);
                }
                Effect::Release(at) => self.release_hold(at),
                Effect::Retire(at) => self.serve_retirement(at),
                Effect::Plane(zone, on) => self.plane(zone, on),
                Effect::ReconcilerCrash(r) => self.crash_reconciler(r),
                Effect::Rerun(at) => self.rerun_held(at),
                Effect::Kill(at) => self.kill(live, at)?,
                Effect::KeepCommand(at) => self.cells[at].keeps.set(true),
                Effect::ForgeReport(member) => self.forging.push(member),
                Effect::ReconcilerRead(at, namespace) => {
                    let stale = match namespace {
                        true => super::Stale::Namespace,
                        false => super::Stale::Record,
                    };
                    let shard = self.cells[at].placement.shard;
                    if let Some(actor) = self.reconcilers.first() {
                        actor.effects.borrow_mut().stale = Some((shard, stale));
                    }
                }
                Effect::AttachForeign(at) => {
                    let volume = self.cells[at].placement.volume;
                    let zone = self.zone_of(at);
                    // The plant changes the run only where a zone double lists the volume.
                    let listed = self.config.planted_at(Plant::ForeignUnlisted, at);
                    let double = self.double(zone);
                    let found = double.and_then(|double| {
                        double.volumes.iter_mut().find(|of| of.volume == volume)
                    });
                    if let Some(of) = found {
                        match listed {
                            true => self.planted = true,
                            false => of.attachments.push(FOREIGN_INSTANCE.to_owned()),
                        }
                    }
                }
                Effect::Handoff(at, ended) => self.hand_off(live, at, ended)?,
                Effect::Crash(member) if self.hosts[member].up == Up::Down => {}
                Effect::Crash(member) => {
                    crashed = true;
                    self.sweep_instance(live, member)?;
                    // The drawn cycles count each host crash here and read its window where the tenures drop.
                    self.cycles.crashes += u32::from(self.config.scenario == Scenario::Cycles);
                    lost.extend(self.lose_host(live, member, Up::Down)?);
                    self.ended_boot(member);
                }
                Effect::EndInstance(member, true) => {
                    crashed |= self.hosts[member].up != Up::Down;
                    lost.extend(self.end_instance(live, member)?);
                }
                Effect::EndInstance(member, false) => self.unlist_instance(member),
                Effect::ListDisk(disk) => self.list_disk(disk),
                Effect::SwapDisk(at) => self.swap_disk(live, at)?,
                Effect::BindDisk(at) => self.bind_disk(at),
                Effect::Return(member) => {
                    returned = true;
                    self.boot_host(member);
                    self.queue_returns(member);
                }
                Effect::Pause(member) => lost.extend(self.lose_host(live, member, Up::Paused)?),
                Effect::Resume(member) => {
                    self.change_deposed(live, member);
                    let was = std::mem::replace(&mut self.hosts[member].up, Up::Running);
                    self.resumed.push((member, self.round));
                    let held = |cell: &&mut super::Cell| was == Up::Paused && cell.holder == member;
                    let cells = self.cells.iter_mut().filter(held);
                    for paused in cells.filter_map(|cell| cell.paused.as_mut()) {
                        paused.resume(self.round);
                    }
                    self.close_losses(live, false);
                    self.read_records(member);
                    self.sync(member);
                }
                Effect::Cut { until, isolated } => {
                    self.drain(live)?;
                    let ends = until.map_or(Ends::Takeover, |at| Ends::Heal(self.host_start + at));
                    let cut: Vec<usize> = (0..self.cells.len())
                        .filter(|&at| isolated.contains(&self.cells[at].holder))
                        .collect();
                    for &at in &cut {
                        self.cells[at].lost_at = Some(self.round);
                    }
                    let holders = cut.iter().map(|&at| (at, self.cells[at].holder));
                    self.host_lost.extend(holders);
                    self.log.host_losses += isolated.len() as u32;
                    self.crashes += isolated.len() as u32;
                    self.open_loss(live, cut, ends)?;
                }
            }
        }
        if crashed {
            self.zone_down(live);
        }
        if !lost.is_empty() || crashed && self.repairs() {
            // The drawn cycles' background INVALIDATEs skip the cells an open loss watches, so a cycles crash's watch
            // ends with its GETs.
            let ends = match lost.is_empty() && self.config.scenario != Scenario::Cycles {
                true => Ends::Repair,
                false => Ends::Hosts,
            };
            self.open_loss(live, lost, ends)?;
        }
        if returned && self.zone_returned(live) {
            // The other zones' shards take another episode's GETs while the returning owners restart.
            self.open_loss(live, Vec::new(), Ends::Hosts)?;
        }
        Ok(())
    }

    pub(super) fn lose_host(
        &mut self,
        live: &mut Live<'_>,
        member: usize,
        up: Up,
    ) -> Result<Vec<usize>, Stopped> {
        match up {
            // The drawn cycles' background GETs to other hosts' shards stay in flight across a crash, so the crash
            // drops its tenures in the window the crash offset drew.
            Up::Down => {
                self.drain_foreground(live)?;
                self.drop_window(live, member);
            }
            _ => self.turns_while(live, (None, "a GET's outcome"), |fleet, live| {
                (fleet.flights.iter()).any(|flight| {
                    let watch = matches!(flight.purpose, Purpose::Neighbour | Purpose::Beside);
                    let own = watch && fleet.cells[flight.at].holder == member;
                    !own && fleet.awaited(live, flight)
                })
            })?,
        }
        if up == Up::Paused {
            self.pause_watches(live, member);
        }
        let mut lost = Vec::new();
        // A tenure whose bring-up is in progress has not served, so its close counts no withdrawal.
        let rising: Vec<usize> = self.rises.iter().map(|rise| rise.at).collect();
        // A tenure the crash drops before its client session opened entered no activation in its shard's history
        // and can reach no sweep, so it owes none (`BringUp::Crashed`). One whose session opened holds an
        // activation the history judges, and stays a tenure that activated and did not sweep.
        let unopened: Vec<usize> = (self.rises.iter())
            .filter(|rise| !rise.opened)
            .map(|rise| rise.at)
            .collect();
        let mut crashed = Vec::new();
        for (at, (cell, serving)) in self.cells.iter_mut().zip(live.iter_mut()).enumerate() {
            if cell.holder != member {
                continue;
            }
            if up == Up::Down
                && let Some(serving) = serving.take()
            {
                let stopped = |flight: &&mut Flight| flight.at == at && flight.taken;
                for flight in self.flights.iter_mut().filter(stopped) {
                    flight.excused |= placed(&serving, flight.get.n).is_some();
                }
                cell.close(&serving, !rising.contains(&at));
                if unopened.contains(&at) {
                    crashed.push((at, serving.tenure));
                }
            }
            cell.lost_at = Some(self.round);
            lost.push(at);
        }
        for (at, tenure) in crashed {
            self.brought_up(at, tenure, super::BringUp::Crashed);
        }
        // A crash ends a fresh activation's process with its replacement never attached: a held activation's,
        // whether the hold is the first activation's or a retry's that ran the restart sequence, and the process
        // of one whose incarnation ended with a rerun exit or a failed role read and left its marker
        // (`Cell::fresh_unread`) with no hold. The activation stays due and retries once the host runs again, so
        // the host's return queues no restart of that cell. A held activation is marked here. One that holds
        // nothing keeps the marker and the boundary its own end set: a second mark would move the boundary
        // past the versions committed since (`Fleet::mark_fresh`). A marker that stands for no retry
        // (`Fleet::fresh_stands`) leaves its cell to the return's restart: its replacement is no longer the
        // record's active volume, or the record named another owner since the marker's boundary.
        let mut fresh = Vec::new();
        if up == Up::Down {
            let round = self.round;
            for (at, cell) in self.cells.iter_mut().enumerate() {
                let held =
                    |(of, held): &(usize, super::volumes::Held)| *of == member && held.activation;
                if cell.held.iter().any(held) {
                    fresh.push(at);
                }
            }
            for &at in &fresh {
                let volume = self.cells[at].placement.volume;
                self.mark_fresh(at, (round, volume, member));
            }
            // Each activation of the crashed member that stays due carries its marker by now.
            let due = |at: usize| {
                (self.cells[at].fresh_unread).is_some_and(|(.., of)| of == member)
                    && self.fresh_stands(at, &self.record_now(at))
            };
            let stopped: Vec<usize> = lost.iter().copied().filter(|&at| !due(at)).collect();
            super::zones::stopped(
                &mut self.returns,
                &mut self.held_at_stop,
                (member, &stopped),
            );
        }
        self.host_lost.extend(lost.iter().map(|&at| (at, member)));
        // A crash also drops each tenure the host still runs for a shard another host took over.
        for (index, &(at, of)) in self.deposed.iter().enumerate() {
            if up == Up::Down
                && of == member
                && let Some(serving) = live[self.cells.len() + index].take()
            {
                self.cells[at].close(&serving, false);
            }
        }
        if up == Up::Down {
            // The crash ends the host's holds: its held entries, its device holds and its held returns.
            let down = self.topology.members[member].host;
            for cell in &mut self.cells {
                cell.held.retain(|(of, _)| *of != member);
                cell.device_holds.remove(&member);
                cell.attempts.retain(|(of, _)| *of != member);
                let kept = cell.recovery.get_mut();
                kept.retain(|(of, _)| *of != down);
                kept.push((down, report::RecoveryStatus::NO_ATTEMPT));
            }
            self.held_returns.retain(|&(_, of)| of != member);
            while let Some(index) = self.parks.iter().position(|parked| parked.member == member) {
                self.leave_park(index, None);
            }
            // The crash ends every process of the host, so the next incarnation queued for an ended tenure of one,
            // or for one that refused, runs nowhere: the return restarts each shard the host held at its stop
            // (`held_at_stop`).
            self.drop_queued(|_, of| of == member);
        }
        // A stopped or paused host's standby processes publish nothing until a later wait reads their role again.
        for at in 0..self.cells.len() {
            self.end_wait(at, member);
        }
        let round = self.round;
        let host = &mut self.hosts[member];
        host.up = up;
        if up == Up::Down {
            host.stopped = round;
            host.agent = None;
            host.inbox.clear();
            host.probes.clear();
            self.nominated.retain(|(of, ..)| *of != member);
            // The crash ends the period that holds a witness with its process: the witness is dropped unread, and
            // the hold with it, which stalls the run's first witness alone.
            if (self.held_witness).is_some_and(|((of, ..), _)| of == member) {
                (self.held_witness, self.witness_hold) = (None, None);
                self.held_read = None;
            }
            self.list_instance(member, InstanceState::Stopped);
        }
        self.log.host_losses += 1;
        self.crashes += 1;
        Ok(lost)
    }

    pub(super) fn pause_watches(&mut self, live: &mut Live<'_>, member: usize) {
        for at in 0..self.cells.len() {
            if self.cells[at].holder != member {
                continue;
            }
            let held = self.flights.iter().any(|flight| flight.at == at);
            if let Some(serving) = live[at].as_mut().filter(|_| held) {
                serving.net.borrow_mut().advance(serving.turn);
                serving.poll_client();
            }
            for flight in std::mem::take(&mut self.flights) {
                let open = self.land_ended(live, flight);
                self.flights.extend(open);
            }
            for flight in self.flights.iter_mut().filter(|flight| flight.at == at) {
                flight.taken |= matches!(flight.purpose, Purpose::Neighbour | Purpose::Beside);
            }
            let renewed = self.renewed(live, at);
            let attached = !self.attach_ended(at);
            self.cells[at].paused = live[at].as_ref().map(|serving| {
                let earlier = self.cells[at]
                    .paused
                    .filter(|of| of.tenure == serving.tenure);
                let earlier = earlier.filter(|_| !renewed);
                let on_time = renewed || earlier.is_some_and(|of| of.on_time && of.renews());
                super::PausedTenure {
                    tenure: serving.tenure,
                    host: serving.host,
                    stopped: self.round,
                    resumed: None,
                    ran: earlier.and_then(|of| of.ran),
                    on_time,
                    open: on_time && super::in_window(serving),
                    attached,
                    lapsed: earlier.is_some_and(|of| of.lapsed),
                    ended: earlier.is_some_and(|of| of.ended),
                }
            });
        }
    }

    pub(super) fn open_loss(
        &mut self,
        live: &mut Live<'_>,
        lost: Vec<usize>,
        ends: Ends,
    ) -> Result<(), Stopped> {
        self.window = true;
        let mut before: Vec<_> = (0..self.cells.len())
            .filter(|&at| {
                let holder = self.cells[at].holder;
                // A tenure whose serving duties ended at an exit serves through no loss, and neither does one whose
                // authority left `Serving`: a planned transfer's withdrawal closes the owner, which then answers no
                // GET, at least one turn before the duties name the tenure's exit.
                let serving = (live[at].as_ref()).is_some_and(|serving| {
                    serving.duty_exit.is_none()
                        && serving.owner.authority_state()
                            == crate::failover::serving::State::Serving
                });
                // A cell that holds a background INVALIDATE of the drawn cycles writes its own coverage page during
                // the loss, and the loss does not watch it.
                let holding = self.holding(live, at);
                let rising = self.rising_at(at);
                let up = self.hosts[holder].up == Up::Running;
                serving && !rising && up && !lost.contains(&at) && !holding
            })
            .map(|at| self.sample(live, at))
            .collect();
        let mut draws = self.draws.take().expect("the run's decisions");
        let due = self.draw_gets(&before, &mut draws);
        self.draws = Some(draws);
        let due = due?;
        for open in &mut self.losses {
            let taken = (open.episode.before.iter()).filter(|sampled| lost.contains(&sampled.at));
            self.released
                .extend(taken.map(|sampled| (open.id, sampled.at)));
            open.episode
                .before
                .retain(|sampled| !lost.contains(&sampled.at));
        }
        for due in &due {
            let shard = self.cells[due.at].placement.shard.get();
            (self.log.arrivals).push((due.round, shard, due.n));
        }
        let refusing = (lost.first()).is_some_and(|&at| {
            self.config
                .planted_at(Plant::NeighborRefusal, self.cells[at].holder)
        });
        let held = (lost.iter())
            .map(|&at| live[at].as_ref().map(|serving| serving.tenure))
            .collect();
        let id = self.loss_seq;
        self.loss_seq += 1;
        before.retain(|sampled| {
            let ended = (self.cells[sampled.at].paused).is_some_and(|paused| paused.ended);
            if ended {
                self.released.insert((id, sampled.at));
            }
            !ended
        });
        self.losses.push(Loss {
            id,
            round: self.round,
            ends,
            lost,
            held,
            episode: super::Episode {
                dropped: true,
                before,
                due,
            },
            refusing,
        });
        Ok(())
    }

    /// Sends each open loss's due GETs, in loss order. A GET due to a shard whose bring-up is in progress waits until
    /// that shard serves, and one due to a shard that already holds one peer's allowance of GETs in flight
    /// ([`bounds::LIMITS`]'s `requests`) waits until one of them settles, so the GETs of several losses that open
    /// together stay inside the allowance the owner grants its one client.
    fn neighbour_gets(&mut self, live: &mut Live<'_>) {
        let allowance = super::bounds::LIMITS.requests as usize;
        for loss in 0..self.losses.len() {
            let since = self.round - self.losses[loss].round;
            let mut later = Vec::new();
            for due in std::mem::take(&mut self.losses[loss].episode.due) {
                let rising = self.rises.iter().any(|rise| rise.at == due.at);
                let in_flight = (self.flights.iter()).filter(|flight| flight.at == due.at);
                let owed = self.owed(live, due.at, self.losses[loss].round + due.round);
                if due.round > since || rising || in_flight.count() >= allowance || owed {
                    later.push(due);
                    continue;
                }
                let super::Due { at: other, n, .. } = due;
                if live[other].is_none() {
                    continue;
                }
                if self.lapsed(live, other) {
                    self.log.left_out.drawn += 1;
                    continue;
                }
                if std::mem::take(&mut self.losses[loss].refusing) {
                    let serving = live[other].as_mut().expect("a serving neighbour");
                    self.planted |= serving.drop_entry(n);
                }
                self.cells[other].requested.push(n);
                self.watching = Some(self.losses[loss].id);
                self.send(live, other, n, Purpose::Neighbour);
                self.watching = None;
            }
            self.losses[loss].episode.due = later;
        }
    }

    fn close_losses(&mut self, live: &Live<'_>, ended: bool) {
        for loss in std::mem::take(&mut self.losses) {
            let moved = (loss.lost.iter().zip(&loss.held)).all(|(&at, held)| {
                (live[at].as_ref()).is_some_and(|serving| Some(serving.tenure) != *held)
            });
            // The settle phase samples every round once it started, so its latest sample is the round before this
            // one's. That sample found every shard settled and came after the loss's round.
            let settled = (self.recon.settle).is_some_and(|phase| phase.turns.is_some());
            let repaired = settled && self.round > loss.round + 1;
            let recovered = loss.ends.reached(self.round, moved, repaired)
                && loss.episode.due.is_empty()
                && (loss.lost.iter())
                    .all(|&at| live[at].is_some() && self.stepping(at) && !self.rising_at(at))
                && (!loss.lost.is_empty() || self.flights.is_empty());
            if recovered || ended {
                self.watch(live, &loss.episode);
            } else {
                self.losses.push(loss);
            }
        }
        self.window = !self.losses.is_empty() && !self.restored(live);
    }

    /// Whether every open loss is restored: each loss that took a shard has each lost shard served by a tenure
    /// other than the one it held at the loss, whose host runs and whose client session is active. A loss that
    /// took no shard, a false suspicion's cut, stays open until `close_losses` closes it.
    pub(super) fn restored(&self, live: &Live<'_>) -> bool {
        let active = |(&at, held): (&usize, &Option<Tenure>)| {
            live[at].as_ref().is_some_and(|serving| {
                Some(serving.tenure) != *held
                    && self.stepping(at)
                    && serving.client.state() == SessionState::Active
            })
        };
        (self.losses.iter())
            .all(|loss| !loss.lost.is_empty() && loss.lost.iter().zip(&loss.held).all(active))
    }

    /// In `Scenario::Replace`, the host loop gives a serving tenure time to publish a checkpoint for the
    /// replacement volume.
    fn replacement_unpublished(&self, live: &Live<'_>) -> bool {
        if !matches!(self.config.scenario, Scenario::Replace(_)) {
            return false;
        }
        (0..self.cells.len()).any(|at| {
            let capturing = live[at].as_ref().is_some_and(|serving| {
                (serving.duties.as_ref()).is_some_and(|duties| duties.captures().refused.is_some())
            });
            self.record_now(at).checkpoint.is_none() && capturing && self.stepping(at)
        })
    }

    pub(super) fn run_hosts<'w>(
        &mut self,
        live: &mut Live<'w>,
        slots: &mut Slots<'w>,
    ) -> Result<(), Stopped> {
        loop {
            self.settle_attempts();
            self.free_unparked(slots);
            self.open_handoff_window(live)?;
            self.step_rises(live)?;
            // If a bring-up reread commits a delayed drop, the pass settles the drop before dispatch.
            self.settle_attempts();
            self.boundary(live)?;
            self.episodes(live, slots)?;
            // A park that ended in a turn of the steps above, or at a crash of its host, frees its slot before the
            // rest of this pass reads or takes one.
            self.free_unparked(slots);
            if let Some(refusal) = self.draw_refusal.take() {
                return Err(Stopped::Choice(refusal));
            }
            // A first activation that is due ends what the displaced volume's processes left queued for its
            // cell, ahead of the queue's turn: none of them runs on the cell before the replacement installs.
            let displaced: Vec<usize> = (self.fresh_dues())
                .filter(|&at| self.record_now(at).active != self.cells[at].placement.volume)
                .collect();
            for at in displaced {
                self.end_displaced(at);
            }
            if self.rerun_first
                && let Some(due) = self.refused_due()
            {
                self.rerun_refused(live, slots, due)?;
                continue;
            }
            // A paused host's processes run nothing, so the period that holds a witness ends once its host runs.
            if let Some((held, since)) = self.held_witness
                && let Some((rounds, _)) = self.witness_hold
                && self.round >= since + rounds
                && self.hosts[held.0].up != Up::Paused
            {
                // The held witness's period runs with the witness still held and the hold still set: the two tell it
                // from every other period, and its process runs no period of its wait until it ends, the rounds it
                // waits for a GET's outcome among them.
                let (member, volume, witness, at) = held;
                let taken = self.take_over(live, slots, member, (volume, witness, at));
                (self.held_witness, self.witness_hold) = (None, None);
                self.held_read = None;
                taken?;
                continue;
            }
            // The held witness has left the inbox: its period read it and has yet to read its clock. The witnesses
            // the agent delivers to that process meanwhile queue as new entries, and the stalled process reads none
            // of them until the held one's period ends. An inbox is one process's own, so every other process reads
            // its witnesses as they arrive.
            let stalled = (self.held_witness).map(|((member, volume, ..), _)| (member, volume));
            let next = (self.nominated.iter())
                .position(|&(member, volume, ..)| Some((member, volume)) != stalled);
            if let Some(entry) = next.and_then(|next| self.nominated.remove(next)) {
                if self.witness_hold.is_some() && self.held_witness.is_none() {
                    self.held_witness = Some((entry, self.round));
                    continue;
                }
                if let Some(rounds) = self.outage_holds(entry.0, entry.2.shard) {
                    self.held_read = Some(self.witness_read(entry.0, entry.3));
                    self.witness_hold = Some((rounds, false));
                    self.held_witness = Some((entry, self.round));
                    continue;
                }
                let (member, volume, witness, at) = entry;
                self.take_over(live, slots, member, (volume, witness, at))?;
                continue;
            }
            if let Some(at) = self.restarts.pop_front() {
                self.restart_named(live, slots, at)?;
                continue;
            }
            self.restart_looked();
            if let Some(due) = self.refused_due() {
                self.rerun_refused(live, slots, due)?;
                continue;
            }
            // A rerun waits until each open loss has sent its drawn GETs, so its load takes no round from them.
            let sent = self.losses.iter().all(|loss| loss.episode.due.is_empty());
            if sent && let Some(at) = self.rerun_due() {
                let (member, tenure, ended) = self.reruns.remove(&at).expect("the due rerun");
                self.rerun(live, slots, (at, member, tenure, ended))?;
                continue;
            }
            // A due activation, a first one or a retry, waits for a free tenure slot of its owner, as a held
            // process's rerun does. The first due activation whose owner has a free slot runs, and a pass of this
            // loop in which none has one counts each due activation unslotted and keeps the loop open.
            let fresh: Vec<usize> = self.fresh_dues().collect();
            let slotted = fresh.iter().copied().find(|&at| {
                let owner = self.member_of(self.record_now(at).owner);
                owner.is_some_and(|owner| slots.free(owner))
            });
            if let Some(at) = slotted {
                self.activate_fresh(live, slots, at)?;
                continue;
            }
            self.log.unslotted += fresh.len() as u32;
            if let Some(due) = self.next_return()? {
                self.neighbour_gets(live);
                self.restarting_return = true;
                let restarted = self.restart_returned(live, slots, due);
                self.restarting_return = false;
                restarted?;
                continue;
            }
            self.neighbour_gets(live);
            self.close_losses(live, false);
            self.zone_settled(live);
            let since = self.round - self.host_start;
            let last = self.faults.last_change().unwrap_or(0);
            let quiet = last + TAIL_ROUNDS;
            let due = self.losses.iter().any(|loss| !loss.episode.due.is_empty());
            let settled = !self.repairs() || self.recon.settled;
            let rerun = self.rerun_due().is_some();
            let waits = self.retaking(live);
            // A held witness keeps the loop open until its period ran. One that a paused host's period holds waits
            // for the host's resume, as a paused host's queued rerun does, and keeps no loop open.
            let holding = (self.held_witness)
                .is_some_and(|((member, ..), _)| self.hosts[member].up != Up::Paused);
            if self.faults.settled()
                && since >= quiet
                && !due
                && settled
                && !rerun
                && self.waves_settled()
                && self.rises.is_empty()
                && !holding
                && !waits
                && !self.refused_first()
                && !self.fresh_first()
                && fresh.is_empty()
                && !self.double_win_due(live)
                && !self.stall_open()
                && !self.ring_open()
                && !self.ended_open()
                && !self.replacement_unpublished(live)
            {
                // The GETs in flight settle first. A tenure whose exit waited for its GET is torn down in the turn
                // below, and a rerun queued meanwhile takes its turn at the top of the loop.
                self.drain(live)?;
                // If a read of the drain's turns commits a delayed drop, its settlement queues the dropping
                // process's next incarnation, which keeps the run open. A parked drop write leaves its attempt
                // pending.
                self.settle_attempts();
                // The drain's turns sampled the settle phase again, so a shard that left its settled state or a
                // reclaim that came due in them keeps the run open.
                let settled = !self.repairs() || self.recon.settled;
                let open = self.rerun_due().is_some() || self.refused_first();
                if settled && !open && !self.ending(live) {
                    break;
                }
            }
            if since > super::cycles::horizon(self.config.scenario, self.horizon) {
                // A standby that still waits to take its shard again, with no witness for `RESEND_WINDOWS` rounds,
                // names the stall.
                return Err(match self.unsent() {
                    Some(at) => self.stalled(Some(at), RESEND),
                    None => self.stalled(None, "the host scenario's settle"),
                });
            }
            self.turn(live);
            // A refused decision stops the run before the next fault step: a runnable-actor refusal before any actor
            // of the round stepped, a reconciler-order refusal before the round's reconcilers stepped.
            if let Some(refusal) = self.draw_refusal.take() {
                return Err(Stopped::Choice(refusal));
            }
        }
        // Every turn on the way to the loop's end takes its refusal: the loop's own turn above, and each turn of a
        // drain inside `turns_while`. A refusal still pending here would end a refused run as one that ran.
        assert!(
            self.draw_refusal.is_none(),
            "a refused decision is pending at the host loop's end: {:?}",
            self.draw_refusal
        );
        for flight in std::mem::take(&mut self.flights) {
            self.interrupt(flight);
        }
        self.close_losses(live, true);
        self.last_boundary(live);
        Ok(())
    }

    /// Whether the settle phase may start this round ([`Fleet::settle_phase`]): every episode healed, every loop
    /// incarnation aged, the crash-table cell's crash behind it, the drawn cycles' returns over
    /// ([`Fleet::returns_done`]) and every zone booted.
    pub(super) fn settle_starts(&self) -> bool {
        let since = self.round - self.host_start;
        let last = self.faults.last_change().unwrap_or(0);
        let healed = since >= last && self.faults.settled();
        let round = self.round;
        let running = (self.reconcilers.iter()).all(|actor| {
            let stopped = super::held_attach::stops(actor.index);
            let aged = round >= actor.started + super::reconcile::AGE_ROUNDS;
            stopped || actor.status == Status::Running && aged
        });
        let crashed =
            !matches!(self.config.scenario, Scenario::Crash(_)) || !self.recon.crashed.is_empty();
        healed
            && running
            && crashed
            && self.returns_done()
            && self.booted_all()
            && !self.ring_open()
    }

    /// Whether the returns of the drawn cycles are over: no return of a shard is queued, no refused return waits for
    /// its rerun ([`Fleet::rerun_refused`]), and no returning shard's restart runs, its first or a rerun, up to the
    /// end of the bring-up it queued ([`Fleet::queue_rise`]). The host loop restarts a returning zone's shards one
    /// after another, and in the drawn cycles, whose zones hold eight shards each, the settle phase starts only once
    /// this holds, so its bound measures the repair after the returns and not the length of the harness's queue. A
    /// return that a device step held ends at the hold; its shard's next restart is a rerun of a held restart
    /// ([`Fleet::rerun_held`]), which this gate leaves to the settle phase. Under the fleet's rerun arm that rerun
    /// is queued at the hold with its return marker ([`Fleet::returning`]), and the gate waits for it as for a
    /// refused return. In a scenario other than the cycles the
    /// returns do not gate the settle phase.
    pub(super) fn returns_done(&self) -> bool {
        use super::owners::Then;
        let rising = (self.rises.iter())
            .any(|rise| matches!(rise.then, Then::Restart { returned: true, .. }));
        self.config.scenario != Scenario::Cycles
            || self.returns.is_empty()
                && self.returning.is_empty()
                && !self.restarting_return
                && !rising
    }

    /// The first cell with a queued rerun whose host is not paused. A paused host's processes run nothing, so its
    /// rerun stays queued until the host resumes; a run that ends with the host still paused leaves it unrun.
    fn rerun_due(&self) -> Option<usize> {
        let mut queued = self.reruns.iter();
        queued.find_map(|(&at, &(member, ..))| (self.hosts[member].up != Up::Paused).then_some(at))
    }

    /// Tracks the settle phase of a run whose reconcilers run. The phase starts at the first round with every
    /// episode healed, every loop incarnation running for [`AGE_ROUNDS`](super::reconcile::AGE_ROUNDS) rounds, every
    /// zone's census covering its live named standbys or its loop out of warm-up, in a crash-table cell the cell's
    /// crash behind it and, in the drawn cycles, the returns over ([`Fleet::returns_done`]): no return queued, none
    /// refused and waiting for its rerun, none running and none whose bring-up rises. Each round it samples whether
    /// every shard serves with a standby or carries a blocker: the first settled round sets `turns`, and a later
    /// unsettled round clears it again. `ReconLog::settled` records
    /// whether the phase has stayed settled through the fixpoint count's ticks or has passed
    /// [`REPAIR_SETTLE_ROUNDS`] with a shard unsettled or no reclaim due. The fixpoint count starts at a settled round
    /// on which [`Fleet::quiet`] returns `true`, no reclaim is due ([`Fleet::unwinding`]) and no end of a down host's
    /// live attach is due ([`Fleet::end_due`]), which holds the start for at most
    /// [`LOSS_ROUNDS`](super::reconcile::LOSS_ROUNDS) behind the host's crash. A run whose shards are all settled
    /// ends only with no reclaim due: while one is due it goes on past the bound, to the host loop's horizon if the
    /// reclaim never completes.
    /// A shard that both serves with a standby and carries a blocker other than `VolumeImpaired` counts as
    /// unsettled.
    pub(super) fn settle_phase(&mut self, live: &Live<'_>) {
        let since = self.round - self.host_start;
        let phase = match self.recon.settle {
            Some(phase) => phase,
            None if self.settle_starts() => {
                let phase = super::reconcile::SettlePhase {
                    started: since,
                    turns: None,
                };
                self.recon.settle = Some(phase);
                phase
            }
            None => return,
        };
        let done = (0..self.cells.len()).all(|at| self.settled_at(live, at).settled());
        let turns = since - phase.started;
        let settled = match (done, phase.turns) {
            (true, None) => Some(turns),
            (true, held) => held,
            (false, _) => None,
        };
        self.recon.settle = Some(super::reconcile::SettlePhase {
            turns: settled,
            ..phase
        });
        // A settled run ends once no reclaim is due and the fixpoint count has covered `FIXPOINT_TICKS` ticks, or, in
        // a run whose loops keep planning steps, after four times as many rounds settled with no reclaim due.
        let unwinding = self.unwinding() || self.fencing();
        if unwinding {
            self.recon.unwound_at = turns;
        }
        let window = u64::from(super::reconcile::FIXPOINT_TICKS) * super::reconcile::TICK_ROUNDS;
        let counted = self.recon.fixpoint_ticks >= super::reconcile::FIXPOINT_TICKS;
        let unwound = self.recon.unwound_at;
        let long = settled.is_some_and(|first| turns - first.max(unwound) >= 4 * window);
        // The standby-target scenario stays settled until a status counts s5 past the zone's standby target.
        let past = self.config.scenario != Scenario::PastTarget || self.recon.past_target > 0;
        let ended = done && !unwinding && (counted || long) && past;
        // Past the bound the run ends for the settle oracle to judge, except while every shard is settled and a
        // reclaim is due: that run goes on until the reclaim completes or the host loop's horizon names the stall.
        let late = turns > REPAIR_SETTLE_ROUNDS && !(done && unwinding);
        self.recon.settled = ended || late || self.ended_done();
        let quiet = self.quiet() && !unwinding && !self.end_due();
        self.recon.sample(done, quiet);
    }

    /// Whether the record of a shard's active volume holds, at `E > 0`, a host outside the shard record's owner and
    /// standby roles whose latest entry reads `Ended`: the reclaim of that attach is due, the owner's drop of its
    /// pair and the loop's `Detach` and `ReleaseAttach`, which end the entry `Gone`. The volume is the one the shard
    /// record names active, whose record the loop plans its reclaims from, and the loop plans none at `E = 0`
    /// (`plan::reclaimable`). Between a replacement's flip and its first activation the record reads `E = 0` and
    /// the cell still runs the displaced volume: no reclaim is due there by the entries of either volume's record.
    /// A flip follows the write of its replacement's attach record, so the active volume's record is stored.
    ///
    /// For an `Ended` entry, `unwinding` defers the reclaim check while `VolumeRecord::ended_pairs` contains
    /// `(event.host, event.seq)` and `Cell::held` contains the member corresponding to `record.owner`.
    pub(super) fn unwinding(&self) -> bool {
        use crate::failover::records::EventKind;
        self.leftover(|at, record, volume, _, event| {
            event.kind == EventKind::Ended && !self.held_owner_drops(at, record, volume, event)
        })
    }

    fn held_owner_drops(
        &self,
        at: usize,
        record: &ShardRecord,
        volume: &records::VolumeRecord,
        event: &crate::failover::records::AttachmentEvent,
    ) -> bool {
        let pinned = (volume.ended_pairs())
            .any(|recorded| recorded.host == event.host && recorded.attach == event.seq);
        let held = |member: usize| (self.cells[at].held.iter()).any(|(of, _)| *of == member);
        pinned && self.member_of(record.owner).is_some_and(held)
    }

    /// Whether the record of a shard's active volume holds, at `E > 0`, a live attach of a down host outside the
    /// shard record's owner and standby roles: the loop's `End` of that attach is due. The zone loop plans the end
    /// of a lost host's attach from the tick on which its evidence reads the host lost (`Zone::ends` in
    /// `failover::zone_loop::plan`), some report periods after the loss, and its plans before that tick hold no
    /// step for the attach; the `Ended` entry its write leaves makes the reclaim due ([`Fleet::unwinding`]). The
    /// takeovers of the lost host's shards can serve with their new standbys inside that wait, so a count that
    /// started on the empty plan would hold the loop's end, detach and release of each such attach.
    ///
    /// The end is due for [`LOSS_ROUNDS`](super::reconcile::LOSS_ROUNDS) rounds behind the host's crash and for none
    /// after. Inside them a loop that ran before the crash reads the host lost. Past them, with the host not read
    /// lost, the count starts over the live attach and holds every write and call the loop makes from there on.
    ///
    /// The bound does not hold for a loop incarnation that started behind the crash. It counts the host's silence
    /// from its own baseline, so it can read the host lost, and plan the end, later than the bound. For that
    /// incarnation the settle phase waits [`AGE_ROUNDS`](super::reconcile::AGE_ROUNDS) behind its start
    /// ([`Fleet::settle_starts`]), and no count starts ahead of the settle phase.
    pub(super) fn end_due(&self) -> bool {
        (0..self.cells.len()).any(|at| self.end_due_at(at))
    }

    pub(super) fn end_due_at(&self, at: usize) -> bool {
        use crate::failover::records::EventKind;
        let down = |host: Host| {
            self.member_of(host).is_some_and(|member| {
                let host = &self.hosts[member];
                host.up == Up::Down && self.round - host.stopped <= super::reconcile::LOSS_ROUNDS
            })
        };
        let retired = |host: Host| self.recon.retired.contains(&host.get());
        let draining = |host: Host| self.draining.contains(&host.get());
        self.leftover_at(at, &|_, _, _, host, event| {
            event.kind == EventKind::Attach && (down(host) || retired(host) || draining(host))
        })
    }

    /// Whether the record of some shard's active volume holds, at `E > 0`, a host outside the shard record's owner
    /// and standby roles whose latest entry satisfies `reads`.
    fn leftover(
        &self,
        reads: impl Fn(
            usize,
            &ShardRecord,
            &records::VolumeRecord,
            Host,
            &crate::failover::records::AttachmentEvent,
        ) -> bool,
    ) -> bool {
        (0..self.cells.len()).any(|at| self.leftover_at(at, &reads))
    }

    fn leftover_at(
        &self,
        at: usize,
        reads: &impl Fn(
            usize,
            &ShardRecord,
            &records::VolumeRecord,
            Host,
            &crate::failover::records::AttachmentEvent,
        ) -> bool,
    ) -> bool {
        let record = self.record_now(at);
        if record.attempts == 0 {
            return false;
        }
        let volume = self.volume_record(record.active);
        let volume = volume.expect("the stored record of a shard's active volume");
        let roles = |host: Host| host == record.owner || record.standby == Some(host);
        let hosts: BTreeSet<Host> = volume.events.iter().map(|event| event.host).collect();
        hosts.into_iter().filter(|&host| !roles(host)).any(|host| {
            volume
                .latest_entry(host)
                .is_some_and(|(_, event)| reads(at, &record, &volume, host, event))
        })
    }

    /// Queues the next incarnation of `member`'s process for cell `at` when `exit` names a rerun
    /// (`host::Exit::Rerun`); `after_loss` tells whether the incarnation that ended followed a loss. The entry keeps
    /// the round a serving tenure's rerun counts from (`Cell::rerun_from`) in [`Fleet::rerun_starts`]. Every other
    /// exit queues nothing here: a parking exit parks, and `Deposed` and `Fault` end the process. A hold queues
    /// nothing here either: its rerun is queued by a script's event ([`Fleet::rerun_held`]) or, under the fleet's
    /// rerun arm, where the hold is recorded ([`Fleet::held_as_marked`]). The
    /// exit is the incarnation's own, so the supervisor of the process reads its end under that exit's label
    /// ([`Fleet::note_exit`]), whether or not a rerun is queued. A rerun exit ended the process where it was
    /// read, at a role read, a refusal or a wait's period, and the queued incarnation is its next run: the child
    /// is marked ended here ([`Fleet::note_waited`]), at every caller, so nothing the host runs for the cell
    /// ahead of that incarnation runs under the child that exited, and the wait runs no period ahead of it
    /// ([`Fleet::awaits_rerun`]). A view period that ended `Stopped` ends no process: its wait goes on, and
    /// nothing is noted for it.
    pub(super) fn queue_rerun(
        &mut self,
        at: usize,
        member: usize,
        exit: &crate::host::Exit,
        after_loss: bool,
    ) {
        match exit {
            crate::host::Exit::Stopped => {}
            crate::host::Exit::Rerun(_) => self.note_waited(member, at, exit),
            _ => self.note_exit(member, at, exit),
        }
        self.schedule_rerun(at, member, exit, after_loss);
    }

    /// The queueing of [`Fleet::queue_rerun`] alone, with no note of `exit`. A park's end calls it with the exit
    /// of the park's last view period, which tells how the park ended and is not the exit of the incarnation
    /// that parked: that incarnation noted its one exit where it parked, and the supervisor reads its end under
    /// that label.
    pub(super) fn schedule_rerun(
        &mut self,
        at: usize,
        member: usize,
        exit: &crate::host::Exit,
        after_loss: bool,
    ) {
        if matches!(exit, crate::host::Exit::Rerun(_)) {
            // The refusal is a first one until the rerun of a refused incarnation marks it (`Fleet::rerun_refused`).
            self.refuse_first((at, member), (self.round, after_loss));
            if let Some(ended) = self.cells[at].rerun_from {
                self.rerun_starts.insert((at, member), ended);
            }
        }
    }

    /// Drops each queued next incarnation whose cell and member `ended` selects and counts it among the dropped
    /// reruns: the rerun of an ended tenure ([`Fleet::reruns`]), and the next incarnation of a process that refused
    /// ([`Fleet::refused`]) with its return marker, its start round and its mark of a refusal that recurred. The
    /// process it was queued for ended, or a new incarnation of that process starts.
    pub(super) fn drop_queued(&mut self, ended: impl Fn(usize, usize) -> bool) {
        let queued = self.reruns.len() + self.refused.len();
        self.reruns.retain(|&at, (member, ..)| !ended(at, *member));
        self.refused.retain(|&(at, member), _| !ended(at, member));
        let left = self.reruns.len() + self.refused.len();
        let dropped = u32::try_from(queued - left).unwrap_or(u32::MAX);
        self.log.rerun_dropped = self.log.rerun_dropped.saturating_add(dropped);
        self.returning.retain(|&(at, member)| !ended(at, member));
        self.rerun_starts
            .retain(|&(at, member), _| !ended(at, member));
        self.recurred.retain(|&(at, member)| !ended(at, member));
    }

    /// The device of cell `at`'s volume completes commands again, and each process that holds the shard
    /// (`Exit::Held`) is due its next incarnation from this round, ahead of the queue's later work
    /// ([`Fleet::queue_held`]).
    pub(super) fn rerun_held(&mut self, at: usize) {
        self.cells[at].device = super::volumes::Device::Up;
        let ended = self.round.saturating_sub(1);
        let held: Vec<usize> = (self.cells[at].held.iter())
            .map(|(member, _)| *member)
            .collect();
        for member in held {
            self.queue_held(at, member, ended);
        }
    }

    /// Queues the next incarnation of `member`'s process for cell `at`, which holds the shard (`Exit::Held`), due
    /// from the round after `ended`, as a first refusal ([`Fleet::recurred`]) with no start round of an earlier
    /// entry ([`Fleet::rerun_starts`]); the next incarnation of an activation's hold (`Held::activation`),
    /// whichever kind it reports, is the activation's retry ([`Fleet::fresh_due`]) while the record names the
    /// installed replacement active and the member's host owner, as every version committed since the hold's
    /// boundary did ([`Fleet::fresh_unbroken`]), and a restart otherwise. The process and device holds belong to
    /// the incarnation that returned `Exit::Held` and stand until the next one starts ([`Fleet::restart_by`], and
    /// [`Fleet::activate_fresh`] for a retry).
    pub(super) fn queue_held(&mut self, at: usize, member: usize, ended: u64) {
        let held = &self.cells[at].held;
        let activation = (held.iter()).any(|(of, held)| *of == member && held.activation);
        let record = self.record_now(at);
        // A held fresh activation's rerun is the activation's retry over its installed replacement, while the
        // record names that replacement active and the member's host owner and no version since the hold's
        // boundary named another owner: a marker behind such a version stands for no retry
        // (`Fleet::fresh_stands`), so that hold reruns as a restart. An activation's hold stands only over the
        // replacement its activation installed: a replacement's first activation sets the placement's volume
        // and clears the cell's holds.
        let volume = self.cells[at].placement.volume;
        let fresh = activation
            && record.active == volume
            && self.member_of(record.owner) == Some(member)
            && self.fresh_unbroken(at, member);
        if fresh {
            self.mark_fresh(at, (ended, volume, member));
            return;
        }
        // The rerun is a first refusal with no start round, whatever marks an earlier entry of the process
        // left behind.
        self.refuse_first((at, member), (ended, true));
        // A returned host's held restart completes its return at this rerun.
        if self.held_returns.remove(&(at, member)) {
            self.returning.insert((at, member));
        }
    }

    /// `member`'s incarnation for cell `at` read `role` and waits: a standby role publishes its `Standby` status
    /// ([`Fleet::publish_wait`]), and any other role ends the `Standby` status the member's process published
    /// before.
    pub(super) fn publish_role(&mut self, at: usize, member: usize, role: crate::host::Role) {
        match role {
            crate::host::Role::Standby { target } => self.publish_wait(at, member, target),
            _ => self.end_wait(at, member),
        }
    }

    /// Ends the `Standby` status `member`'s process published for cell `at`, and with it the status its wait
    /// published (`Cell::published`): its takeover acquired the shard's tenure, its incarnation read another role,
    /// the process ended at an exit or at a failed role read, its host stopped or paused, or a view period of the
    /// waits ran no period for it or ended other than `Exit::Stopped`. Its next incarnation or view period, if any,
    /// publishes what it reads.
    pub(super) fn end_wait(&mut self, at: usize, member: usize) {
        if (self.cells[at].waiting).is_some_and(|(of, ..)| of == member) {
            self.cells[at].waiting = None;
        }
        self.roleless.remove(&(at, member));
        self.forget_published(at, member);
    }

    /// Forgets the status `member`'s wait published for cell `at` (`Cell::published`): its wait ended, or a new
    /// incarnation of its process publishes from its own role read.
    pub(super) fn forget_published(&mut self, at: usize, member: usize) {
        let host = self.topology.members[member].host;
        let mut published = self.cells[at].published.borrow_mut();
        published.retain(|(of, _)| *of != host);
    }

    /// The wait of `member`'s incarnation for cell `at` publishes `Standby` with the target its role read
    /// returned and the active volume of the record version that read returned: the newest committed version with
    /// that target, read from the store with no request.
    pub(super) fn publish_wait(
        &mut self,
        at: usize,
        member: usize,
        target: crate::failover::retire::Target,
    ) {
        self.forget_published(at, member);
        let versions = self.cells[at].history(&self.store);
        let read = (versions.iter().rev())
            .find(|record| crate::failover::retire::Target::of(record) == target)
            .expect("a committed version with the target the role read returned");
        self.cells[at].waiting = Some((member, target, read.active));
    }

    /// Records that `member`'s process waits as the named standby of cell `at` after the next incarnation of a
    /// takeover or of a refused restart, while the record names another owner.
    pub(super) fn retake(&mut self, at: usize, member: usize) {
        let record = self.record_now(at);
        let host = self.topology.members[member].host;
        if record.standby == Some(host) && record.owner != host {
            self.retakes.insert(at, member);
            self.retaken.insert(at, self.round);
        }
    }

    /// Records that an agent addressed `member`'s standby process of `shard` a witness for `target` this round.
    pub(super) fn witness(
        &mut self,
        member: usize,
        shard: u32,
        target: crate::failover::retire::Target,
    ) {
        let seen = self.witnessed.entry((member, shard)).or_default();
        match seen.iter_mut().find(|(of, _)| *of == target) {
            Some(last) => last.1 = self.round,
            None => seen.push((target, self.round)),
        }
    }

    /// The first cell of [`Fleet::retakes`] whose standby has waited, with the record naming a target an agent
    /// addressed it a witness for, for more than [`RESEND_WINDOWS`] rounds since the later of the last such witness
    /// and the start of its wait. The fleet reads the witnesses the agents addressed: a nomination reached the standby, the
    /// record still names its target, the standby still waits, and no witness followed in that many windows.
    /// `Fleet::turn` alone advances the round, after the agents' turns, so each round that passes is one window in
    /// which the agents turned. A standby that was never addressed a witness for the record's present target names
    /// no cell, whatever witnesses for other targets it was addressed, and neither does one whose host booted since
    /// the last such witness: the witnesses are its running agent's (`Fleet::boot_host`). A paused standby publishes
    /// no status, so no agent addresses it a witness: its wait names no cell while its host is paused, and its
    /// window counts from the round the host last resumed.
    pub(super) fn unsent(&self) -> Option<usize> {
        self.retakes.iter().find_map(|(&at, &member)| {
            if self.hosts[member].up == Up::Paused {
                return None;
            }
            let resumed = self.resumed.iter().rev().find(|(of, _)| *of == member);
            let since = (*self.retaken.get(&at)?).max(resumed.map_or(0, |&(_, round)| round));
            let shard = self.cells[at].placement.shard.get();
            let present = crate::failover::retire::Target::of(&self.record_now(at));
            let seen = self.witnessed.get(&(member, shard))?;
            let &(_, last) = seen.iter().find(|(target, _)| *target == present)?;
            (self.round.saturating_sub(last.max(since)) > RESEND_WINDOWS).then_some(at)
        })
    }

    /// Whether a standby waits on a takeover still to run: some cell of [`Fleet::retakes`] has no tenure, or only
    /// the tenure an open loss took from it, which an isolated owner keeps unreachable; its record still names the
    /// waiting member standby of an owner other than its host, and that member runs. A wait whose host is paused
    /// stays recorded and holds no run open, as a paused host's rerun does (`Fleet::rerun_due`): the host loop
    /// waits on it again once the host resumes. A wait whose host stopped ended with its process, and one the cell
    /// or the record no longer bears out is over.
    pub(super) fn retaking(&mut self, live: &Live<'_>) -> bool {
        let waiting: Vec<usize> = (self.retakes.iter())
            .filter(|&(&at, &member)| {
                let record = self.record_now(at);
                let host = self.topology.members[member].host;
                let tenure = live[at].as_ref().map(|serving| serving.tenure);
                let lost = (self.losses.iter())
                    .flat_map(|loss| loss.lost.iter().zip(&loss.held))
                    .any(|(&of, held)| of == at && *held == tenure);
                (tenure.is_none() || lost)
                    && record.standby == Some(host)
                    && record.owner != host
                    && self.hosts[member].up != Up::Down
            })
            .map(|(&at, _)| at)
            .collect();
        self.retakes.retain(|at, _| waiting.contains(at));
        let mut members = self.retakes.values();
        members.any(|&member| self.hosts[member].up == Up::Running)
    }

    pub(super) fn ring_open(&self) -> bool {
        let since = self.round - self.host_start;
        let moved = |(shard, holder): (u32, u64)| {
            (self.log.takeovers.iter()).any(|attempt| {
                attempt.shard == shard && attempt.host != holder && attempt.refused.is_none()
            })
        };
        matches!(self.config.scenario, Scenario::HeldRing)
            && since <= RING_ROUNDS
            && !RING.into_iter().all(moved)
    }

    /// Whether a first refusal still waits for its next incarnation's turn: an entry of [`Fleet::refused`] outside
    /// [`Fleet::recurred`] whose host is not paused. The host loop runs that turn before it ends; a refusal that
    /// recurred holds no run open.
    pub(super) fn refused_first(&self) -> bool {
        (self.refused.keys())
            .any(|key| !self.recurred.contains(key) && self.hosts[key.1].up != Up::Paused)
    }

    /// Whether a fresh activation refused for the first time still waits for its retry's turn: a cell whose
    /// activation stays due (`Cell::fresh_unread`) outside [`Fleet::recurred`], while the record names the marker's
    /// replacement active and its member, the cell's holder, owner, as every version since the marker did, and that
    /// host runs, as [`Fleet::fresh_due`] requires of a retry. The host loop runs that turn before it ends; a retry
    /// that is refused again, and a marker the record no longer bears out, hold no run open.
    pub(super) fn fresh_first(&self) -> bool {
        (0..self.cells.len()).any(|at| {
            let cell = &self.cells[at];
            let record = self.record_now(at);
            cell.fresh_unread.is_some_and(|(_, volume, member)| {
                record.active == volume
                    && member == cell.holder
                    && self.member_of(record.owner) == Some(member)
                    && self.fresh_unbroken(at, member)
                    && !self.recurred.contains(&(at, member))
                    && self.hosts[member].up == Up::Running
            })
        })
    }

    /// The first cell of [`Fleet::refused`] whose next incarnation is due: the round its entry carries is before this
    /// round and its host is not paused. The next incarnation of a serving tenure's rerun ([`Fleet::rerun_starts`])
    /// waits, as that rerun did, until each open loss has sent its drawn GETs, so its load takes no round from them.
    pub(super) fn refused_due(&mut self) -> Option<(usize, usize, bool)> {
        let round = self.round;
        let sent = self.losses.iter().all(|loss| loss.episode.due.is_empty());
        // A paused host's rerun stays queued until the host resumes.
        let key = (self.refused.iter())
            .find(|(key, (ended, _))| {
                *ended < round
                    && self.hosts[key.1].up != Up::Paused
                    && (sent || !self.rerun_starts.contains_key(key))
            })
            .map(|(&key, _)| key)?;
        let (_, after_loss) = self.refused.remove(&key)?;
        Some((key.0, key.1, after_loss))
    }

    /// # Errors
    ///
    /// `Stopped::Stalled`, naming the cell's shard and the GET's outcome, when a GET is still in flight after the
    /// fleet's wait, and `Stopped::Choice` when a turn's decision was refused, as `Fleet::turns_while` returns them.
    pub(super) fn drain_cell(&mut self, live: &mut Live<'_>, at: usize) -> Result<(), Stopped> {
        self.turns_while(live, (Some(at), "a GET's outcome"), |fleet, live| {
            fleet.answers(live, at) && fleet.flights.iter().any(|flight| flight.at == at)
        })
    }

    /// `member`'s takeover of the shard `witness` names, on `volume`: one period of the production standby wait
    /// (`owners::stand_by`) that reads the witness its host received at `received`, and, when that period ends
    /// `Rerun::Takeover`, the process's next incarnation, which reads its role and recovers. A host that does not
    /// run or that holds the cell starts no period, and neither does one whose records no longer name it standby of
    /// the shard on `volume` ([`Fleet::addressed`]). A process that ended at a rerun exit and whose next
    /// incarnation is queued starts none either ([`Fleet::awaits_rerun`]): no period reads the witness, as none
    /// reads one that a host receives while it does not run, and the agent's next witness reaches the wait that
    /// the queued incarnation's role read starts.
    ///
    /// A tenure the period or that incarnation acquires fences the tenure it deposes, makes `member` the cell's
    /// holder and rises from the source it carries: warm where the shard record the takeover read names a
    /// checkpoint, and cold where the record names none, as over a replacement before its first tenure
    /// publishes, where the bring-up rewrites the roots and the tenure retains nothing. Every other ending leaves
    /// the shard as the arms below state.
    pub(super) fn take_over<'w>(
        &mut self,
        live: &mut Live<'w>,
        slots: &mut Slots<'w>,
        member: usize,
        (volume, witness, received): (VolumeId, Revalidated, u64),
    ) -> Result<(), Stopped> {
        let Some(at) = self.cell_of(witness.shard) else {
            return Ok(());
        };
        if self.hosts[member].up != Up::Running || self.cells[at].holder == member {
            return Ok(());
        }
        // The queued incarnation is the ended process's next run and takes the one start behind its exit. A
        // period ahead of it would take that start, and the incarnation a second one behind an end that no
        // exit produced.
        if self.awaits_rerun(member, at) {
            return Ok(());
        }
        let of = self.topology.members[member];
        let cell = &self.cells[at];
        let shard = cell.placement.shard;
        // Under the plant the successor's host drops each witness for a shard whose takeover it refused `TakeOver`,
        // as an agent that keeps no nomination would.
        let lost = Some(super::restarting::Takeover::Unknown { commit: false });
        let refused = (self.log.takeovers.iter()).any(|attempt| {
            (attempt.shard, attempt.host) == (shard.get(), of.host.get())
                && attempt.refused.as_deref() == Some("TakeOver")
        });
        if self.config.scenario.takeover_cell() == lost
            && refused
            && self.config.planted(Plant::DroppedNomination)
        {
            self.retakes.remove(&at);
            self.planted = true;
            return Ok(());
        }
        // The standby reads the witness on its own host's clock when its wait's period takes it from the inbox. The
        // host loop takes a witness from the inbox once the round that delivered it has ended, so the clock credits
        // that one round: a witness taken at once reads in the round it arrived, and one that waited behind other
        // work reads a round later for each round it waited.
        let held =
            (self.held_witness).is_some_and(|((of, on, ..), _)| (of, on) == (member, volume));
        let held_read = match held {
            true => self.held_read.take(),
            false => None,
        };
        let consumed = held_read.unwrap_or_else(|| self.witness_read(member, received));
        // The lapse reads the witness's own deadline at the consumption time, apart from the takeover's acceptance.
        let queued = self.retries.remove(&(member, at));
        let retry = queued || self.retry_at_mark(at, member).is_some();
        let fresh = retry || consumed < witness.until_us;
        if !self.addressed(member, volume, witness.shard) {
            self.log.lapsed += 1;
            return Ok(());
        }
        // The planted defect of the lapsed-witness case: the held witness's period reads it at its send time.
        let sent_clock = self.witness_hold.is_some_and(|(_, sent)| sent) && held;
        let read_at = if sent_clock { received } else { consumed };
        // The tenure the takeover deposes keeps serving the GETs in flight to it until each has its outcome, as
        // `serve::teardown` holds an ended tenure: the takeover waits for them.
        self.drain_cell(live, at)?;
        // The stale-view cell's predecessor takes its turn before the attempt's command window opens, as it does
        // before the incarnation's: a Report its owner submits in that turn is no command of this period.
        self.stale_report_answered(live, at);
        let cell = &self.cells[at];
        let (pair, local) = cell.local_of(member).expect("the standby's local record");
        let table = std::rc::Rc::clone(&cell.world.reservation);
        let from = table.borrow().log.len();
        // Under the plant the fencer starts the device before the period, while the record still names the lost
        // owner, and the period's CAS-BEFORE-DEVICE assertion fails.
        let early = self.config.planted_at(Plant::EarlyDevice, at);
        self.planted |= early;
        self.successive_arm(at, member);
        // A park that ended in a turn of the wait above frees its slot before this period takes one.
        self.free_unparked(slots);
        let ground = slots.take(member);
        let start = self.restart_start((at, member), true);
        // The period's client reaches the store as the host's owner process for the cell does. It keeps the records
        // its role read returned, as a view period's does, and logs the reply of each shard-record write.
        let returned = std::rc::Rc::default();
        let acked = super::owners::Acked::default();
        let zone = self.zone_of(at);
        // When the witness is live at `read_at` and `self.double(zone)` is `None`, the fleet fences the lost owner on
        // the zone loop's behalf before the takeover.
        let acts = read_at < witness.until_us;
        let fence = (acts && self.double(zone).is_none())
            .then(|| (self.store.clone(), shard, of.host, witness.target));
        let fenced = std::rc::Rc::default();
        let logged = super::owners::AckLogged {
            inner: super::owners::Returning {
                inner: super::owners::Fencing {
                    inner: self.owner_store(member, at),
                    fence,
                    commits: std::rc::Rc::clone(&fenced),
                },
                returned: std::rc::Rc::clone(&returned),
                written: Default::default(),
            },
            log: &acked,
        };
        let period_client = Client::open(logged, self.hosts[member].log.clone());
        let mut period_client = period_client.expect("a host's store client");
        let persist = |_| Ok(local.0.clone().expect("the standby's local record"));
        let tried = self.cells[at].marked(of.host).recovery(0).attempts;
        let mut plane = self.takeover_plane(at, member);
        let (round, run, mut settling) = self.period(member, at);
        let stood = super::owners::stand_by(
            (&self.cells[at], of, pair),
            ((round, run, &mut settling), &self.store),
            ground.0,
            (&mut period_client, &mut plane, &local),
            (Some((witness, read_at)), early, Some(&acked)),
            persist,
        );
        self.keep_settling(member, at, run, settling);
        drop(period_client);
        self.fence_commits += fenced.get();
        // The period's own account of its nomination, its read and its write, for its row. The send's round is the
        // round of the receive time the period was given: the agent's turn that addressed the witness stands in
        // that round.
        let account = {
            use crate::failover::records::Record;
            let key = crate::storage::store::Key::Shard(shard);
            let returned: &std::cell::RefCell<super::owners::Returned> = &returned;
            let read = (returned.borrow().get(&key))
                .and_then(|item| ShardRecord::decode(&item.value).ok())
                .filter(|record| record.shard == shard);
            let sent = (received / H).saturating_sub(self.host_start);
            Consumed {
                nomination: (sent, of.host.get(), shard.get(), witness.target),
                read,
                wrote: acked.last_written(shard),
            }
        };
        if !fresh {
            // A period acts on its witness when it returns a tenure or ends with a takeover's exit; a role-read
            // rerun reads no witness. Any device command and any shard-record write the period issued, whatever its
            // reply, counts too.
            use crate::host::{Exit, Rerun};
            let took = matches!(
                &stood,
                super::owners::Stood::Tenure(..)
                    | super::owners::Stood::Ended(
                        Exit::Rerun(Rerun::Takeover | Rerun::Unwound) | Exit::Held { .. },
                        _
                    )
            );
            let commands = super::owners::commands_since(&table, from).len();
            self.log.lapsed += 1;
            let wrote = acked.writes() > 0;
            self.log.lapsed_acted += u32::from(took || commands > 0 || wrote);
        }
        let (ended, firings) = (self.round - self.host_start, self.faults.firings.len());
        let attempt = |refused| Attempt {
            shard: shard.get(),
            host: of.host.get(),
            refused,
            commands: super::owners::commands_since(&table, from),
            round: ended,
            firings,
            consumed: Some(account),
        };
        let closed = self.restart_close(at, start);
        let mut closed = match &stood {
            super::owners::Stood::Tenure(tenure, ..) => {
                closed.map(|closed| closed.returned(tenure.target()))
            }
            super::owners::Stood::Ended(exit, refusal) => {
                self.restart_end(at, closed, Self::refused_ending(exit, *refusal));
                None
            }
        };
        // Whether the next incarnation after `Rerun::Takeover` restarted through its lineage arm.
        let mut lineage = false;
        if let super::owners::Stood::Ended(exit, _) = &stood {
            self.cells[at].note_wait_exit(super::owners::Wait::Nominated, exit);
        }
        let (tenure, control, now) = match stood {
            super::owners::Stood::Tenure(tenure, control, now) => {
                // The standby that acquired the tenure waits no more.
                self.end_wait(at, member);
                self.log.takeovers.push(attempt(None));
                (tenure, control, now)
            }
            // The takeover's refusal ends the incarnation, and the next one reads its role and recovers.
            super::owners::Stood::Ended(
                crate::host::Exit::Rerun(crate::host::Rerun::Takeover),
                refusal,
            ) => {
                let exit = crate::host::Exit::Rerun(crate::host::Rerun::Takeover);
                self.note_exit(member, at, &exit);
                let blocker = super::owners::blocker(&exit, refusal);
                self.takeover_blockers
                    .push((self.log.takeovers.len(), blocker.clone()));
                self.log.takeovers.push(attempt(Some(blocker)));
                let mut local = super::owners::OwnerLocal(local, self.cells[at].hold.clone());
                let mut plane = crate::failover::fresh::tests::plane();
                let mut refusals = crate::failover::fresh::Refusals::default();
                let sources = (&mut local, &mut plane, &mut refusals);
                self.successive_stopped(at, member, pair, from);
                let start = self.restart_start((at, member), false);
                // The next incarnation opens its own store client over the host's durable watermark log: a takeover
                // read that withdrew the ending incarnation's client withdraws none of the next one's.
                let mut client = self.owner_client(member, at);
                let restart_from = self.cells[at].world.reservation.borrow().log.len();
                let cell = (&self.cells[at], of, pair);
                let started = self.start(member, at);
                let (incarnation, role, _) =
                    super::owners::incarnate_read(cell, started, ground.0, &mut client, sources);
                self.note_ended(member, at, &incarnation);
                let restarted = self.restart_close(at, start);
                let restarted = restarted.map(|closed| closed.of(&incarnation));
                let restarted = match &incarnation {
                    super::owners::Incarnation::Tenure(..) => restarted,
                    super::owners::Incarnation::Waits(role) => {
                        self.restart_end(at, restarted, Self::waiting_ending(role));
                        None
                    }
                    super::owners::Incarnation::Ended(exit, refusal) => {
                        let ending = Self::refused_ending(exit, *refusal);
                        self.restart_end(at, restarted, ending);
                        None
                    }
                    super::owners::Incarnation::Unread(error) => {
                        self.restart_end(at, restarted, Self::unread_ending(error));
                        None
                    }
                };
                match incarnation {
                    super::owners::Incarnation::Tenure(tenure, control, now) => {
                        self.end_wait(at, member);
                        let attempt = self.log.takeovers.last_mut().expect("the refused attempt");
                        attempt.refused = None;
                        closed = restarted;
                        lineage = tenure.lineage();
                        (tenure, control, now)
                    }
                    super::owners::Incarnation::Ended(exit, refusal) => {
                        let unheld = crate::host::Exit::Refused(crate::host::Refusal::Restart(
                            crate::failover::restart::Check::Unheld,
                        ));
                        match exit == unheld {
                            true => self.park(slots, (at, member, restart_from), ground.0, &exit),
                            false => slots.put_back(member, ground.0),
                        }
                        drop(client);
                        self.end_wait(at, member);
                        self.queue_rerun(at, member, &exit, true);
                        if let crate::host::Exit::Held { recovery } = exit {
                            let role = role.expect("the role an ended incarnation read");
                            self.held_as_marked(
                                at,
                                member,
                                super::volumes::Held::of_role(role, refusal),
                                recovery,
                            );
                        }
                        let cell = &mut self.cells[at];
                        cell.flip_requests +=
                            usize::from(matches!(exit, crate::host::Exit::Retire(_)));
                        cell.blockers.push(super::owners::blocker(&exit, refusal));
                        // The takeover's write may have committed with no reply. Under a record that names the
                        // member's host owner the process keeps the shard that write gave it however its next
                        // incarnation ended, on a healthy volume as on a stalled or lost one.
                        self.hold_taken(live, at, member);
                        return Ok(());
                    }
                    // The next incarnation read the predecessor's record and waits as standby: the agent's next
                    // witness for the shard starts its takeover.
                    super::owners::Incarnation::Waits(role) => {
                        slots.put_back(member, ground.0);
                        self.publish_role(at, member, role);
                        self.retake(at, member);
                        return Ok(());
                    }
                    // A failed role read is the shard's blocker, which the settle check reads, and ends the
                    // incarnation with `Rerun::Records`. The takeover's write may have committed with no reply:
                    // under a record that names the member's host owner the process keeps the shard, as after an
                    // exit.
                    super::owners::Incarnation::Unread(error) => {
                        slots.put_back(member, ground.0);
                        self.end_wait(at, member);
                        self.cells[at].blockers.push(format!("{error:?}"));
                        self.hold_taken(live, at, member);
                        let records = crate::host::Exit::Rerun(crate::host::Rerun::Records);
                        self.queue_rerun(at, member, &records, true);
                        return Ok(());
                    }
                }
            }
            super::owners::Stood::Ended(exit, refusal) => {
                slots.put_back(member, ground.0);
                // `Stopped` ends a period that started no takeover, or whose takeover refused with its compare-and-swap
                // uncommitted and no device command issued: the wait goes on in place. `Rerun(RoleChanged)` and
                // `Rerun(Records)` end a period at its role read, before any takeover, and end the process; the
                // production supervisor then runs the standby process again. The fleet logs the attempt and queues
                // that next incarnation below. A takeover that unwound fails the period in `owners::stand_by`.
                //
                // A period whose witness lapsed starts no takeover, which the lapse rule judges, so it logs no
                // attempt; its status ends or follows its role read as any period's does.
                if exit != crate::host::Exit::Stopped {
                    self.end_wait(at, member);
                    if fresh {
                        self.log
                            .takeovers
                            .push(attempt(Some(super::owners::blocker(&exit, refusal))));
                    }
                    // A takeover that ends `Exit::Held` holds the shard as a held restart does, and its exit is
                    // the shard's blocker. The hold stands for its process until the hold's rerun. Every other
                    // exit ended the wait's process at this period, as an idle period's does: the supervisor
                    // reads the child's end under that label where the host next runs the process, which takes a
                    // start of its own from the core.
                    if let crate::host::Exit::Held { recovery } = exit {
                        self.cells[at].refuse(super::owners::blocker(&exit, refusal), false);
                        let held = super::volumes::Held::of_takeover(refusal);
                        self.held_as_marked(at, member, held, recovery);
                    } else {
                        self.note_waited(member, at, &exit);
                    }
                    // Under a record that names the member's host owner the process keeps the shard however
                    // its period ended, and the hold deposes the live tenure of the cell's earlier holder. A
                    // period that reads the restart role ends `Rerun(RoleChanged)` ahead of any takeover, and a
                    // crash of its host before the queued incarnation's turn then counts the shard among the ones
                    // the host held.
                    self.hold_taken(live, at, member);
                } else {
                    // The wait goes on, and its status comes from the role read this period made.
                    self.publish_read(at, member, &returned);
                    if fresh && self.record_now(at).owner != of.host {
                        let stopped = attempt(Some("Stopped".to_owned()));
                        let marked = self.cells[at].marked(of.host).recovery(0);
                        let stale = marked.attempts != tried
                            && marked.check == Some(report::RecoveryCheck::Stale);
                        if stale && acked.writes() == 0 && stopped.commands.is_empty() {
                            let refused = (ended, of.host.get(), shard.get());
                            self.log.stale_refusals.push(refused);
                        }
                        self.log.takeovers.push(stopped);
                    }
                }
                // The host loop runs the next incarnation of a period that ended with a rerun exit: its role read
                // finds the wait again (`Fleet::retake`), or the restart role under a record that names its host
                // owner.
                self.queue_rerun(at, member, &exit, true);
                return Ok(());
            }
        };
        // The takeover's preempt, or the preempt of the restart after a refused takeover, fenced the deposed tenure:
        // its `Fenced` step precedes every turn the fleet runs from here.
        self.fence_committed(at, member);
        self.note_deposed_unopened(live, at);
        if let Some(deposed) = live[at].take() {
            live.push(Some(deposed));
            self.depose(at, self.cells[at].holder);
            self.part_routes(at);
            self.successive_deposed(live, at);
        }
        let serving_own = self.serves_own(live, member);
        self.log.loads_beside_service += u32::from(serving_own);
        self.cells[at].holder = member;
        let lost_at = self.cells[at].lost_at.unwrap_or(self.round);
        self.offer_beside(live, at);
        let charged = self.restart_charge(closed.as_ref());
        self.restart_defer(live, charged);
        let deferred = self.restart_waited(closed.as_ref());
        let risen = self.rise(live, ground, (at, pair), (*tenure, control, now));
        self.restart_rising(at, closed, (charged, deferred));
        let then = super::owners::Then::TakeOver {
            member,
            lost_at,
            lineage,
        };
        self.queue_rise(live, at, risen, then)
    }

    /// [`Fleet::take_over`] and [`Fleet::hold_taken`] call `note_deposed_unopened` before deposing the live tenure.
    fn note_deposed_unopened(&mut self, live: &Live<'_>, at: usize) {
        let Some(deposed) = live[at].as_ref().map(|serving| serving.tenure) else {
            return;
        };
        let unopened =
            |rise: &super::owners::Rise| (rise.at, rise.tenure) == (at, deposed) && !rise.opened;
        if self.rises.iter().any(unopened) {
            self.brought_up(at, deposed, super::BringUp::Deposed);
        }
    }

    /// [`Fleet::hold_as_owner`] for a takeover by `member` that ended short of a tenure. Where the record names
    /// `member`'s host owner and another member holds the cell, the hold deposes that member's live tenure
    /// (`Fleet::depose_other`), as the takeover's tail does behind a returned tenure, and [`Fleet::note_deposed_unopened`]
    /// marks the live tenure as `BringUp::Deposed` before deposition if its rise has not opened its client session. The hold deposes it whichever write made the record name
    /// the host: the period's own takeover, or a write the period read ahead of any takeover, where it ends
    /// `Rerun(RoleChanged)`. The hold acts only when the record names `member`'s host as owner.
    fn hold_taken<'w>(&mut self, live: &mut Live<'w>, at: usize, member: usize) {
        let owner = self.record_now(at).owner == self.topology.members[member].host;
        if owner && self.cells[at].holder != member {
            self.note_deposed_unopened(live, at);
        }
        self.hold_as_owner(live, at, member);
    }

    /// Whether `member` holds a live tenure, its bring-up ended, of a shard its placement names it owner of: the
    /// shards [`Fleet::offer_beside`] offers a GET while the member loads another.
    pub(super) fn serves_own(&self, live: &Live<'_>, member: usize) -> bool {
        (0..self.cells.len()).any(|at| {
            let cell = &self.cells[at];
            cell.holder == member
                && cell.placement.owner == member
                && live[at].is_some()
                && !self.lapsed(live, at)
                && !self.rising_at(at)
        })
    }

    /// Offers one GET to each shard that the host loading cell `at` serves and that has no GET in flight, for the
    /// shard's first object outside its acknowledged INVALIDATE. The offer adds no request to a shard that holds
    /// one, so each shard stays inside the one-peer allowance `bounds::requests` keeps.
    fn offer_beside(&mut self, live: &mut Live<'_>, at: usize) {
        let member = self.cells[at].holder;
        for other in 0..self.cells.len() {
            let cell = &self.cells[other];
            let idle = self.flights.iter().all(|flight| flight.at != other);
            let rising = self.rising_at(other);
            if other == at || cell.holder != member || live[other].is_none() || !idle || rising {
                continue;
            }
            let objects = 1..=self.config.shape.objects;
            let Some(n) = objects.into_iter().find(|n| !cell.invalidated.contains(n)) else {
                continue;
            };
            if self.lapsed(live, other) {
                self.log.left_out.beside += 1;
                continue;
            }
            let taken = (self.losses.iter()).any(|loss| loss.lost.contains(&other));
            let purpose = if taken {
                Purpose::Beside
            } else {
                Purpose::Neighbour
            };
            self.cells[other].requested.push(n);
            self.send(live, other, n, purpose);
        }
    }
    /// `member`'s agent's view of cell `at`'s shard record, through a client whose requests the fleet counts as
    /// record views (`Fleet::viewed`). An unavailable or absent record keeps the host's last read of that record, and so
    /// does a regressed one under the store-kill profile; any other read error stops the run, since the fleet does
    /// not model the client's withdrawal on it.
    pub(super) fn read_record(&mut self, member: usize, at: usize) {
        let shard = self.cells[at].placement.shard;
        let counted = Faulted {
            inner: super::reconcile::Counted {
                inner: self.store.clone(),
                counts: self.viewed.clone(),
            },
            actor: member as u32,
            faults: self.faults.store.clone(),
        };
        let mut client = Client::open(counted, self.hosts[member].log.clone());
        let read = (client.as_mut().expect("a host's store client"))
            .read::<ShardRecord>(Key::Shard(shard));
        let kill = self.config.profile == super::Profile::Arm(super::faults::Hostile::StoreKill);
        let Some(read) = viewed(member, read, kill) else {
            self.hosts[member].unread = true;
            return;
        };
        let records = &mut self.hosts[member].records;
        match records.iter_mut().find(|record| record.shard == shard) {
            Some(slot) => *slot = *read.value(),
            None => records.push(*read.value()),
        }
    }

    /// `whole` is the value of `swept_whole` before the sweep sends its GET for `n`.
    pub(super) fn stale_hit(&mut self, at: usize, n: u8, whole: u32, tenure: Tenure) {
        let invalidated = self.cells[at].excludes(tenure, n);
        self.log.stale_hits += u32::from(invalidated && self.swept_whole > whole);
    }

    /// Sweeps cell `at`'s recovered tenure and records its recovery and its charge, and once the hosts started, the
    /// sweep's row (`HostLog::sweeps`). `after_loss` arms the plants of a recovery after a crash or a host loss;
    /// `lost_tenure` records whether that fault dropped a live tenure.
    pub(super) fn recovered(
        &mut self,
        live: &mut Live<'_>,
        at: usize,
        tenure: Tenure,
        rounds: u64,
        (after_loss, lost_tenure): (bool, bool),
    ) -> Result<(), Stopped> {
        self.cells[at].look(tenure);
        let retained = match self.cells[at].cold || self.cells[at].dropped {
            true => 0,
            false => self.config.shape.objects,
        };
        let objects = self.config.shape.objects;
        let first = (1..=objects).find(|n| !self.cells[at].invalidated.contains(n));
        let serving = live[at].as_mut().expect("the recovered tenure");
        let recovery = serving.owner.recovery_report();
        let (peak_bytes, saturated) = (recovery.io_peak_bytes, recovery.io_saturated_windows);
        let share = share_of(serving.storage);
        let (mut read_bytes, pass_bytes) = super::device_reads(serving);
        if after_loss
            && self.config.planted_at(Plant::RestoredEntryMiss, at)
            && let Some(n) = first
        {
            let mut turn = super::cell_turn(&mut self.flights, at);
            let world = &mut self.cells[at].world;
            let dropped = super::drop_from_ram(serving, n, &mut |serving| turn(world, serving));
            self.planted |= dropped;
        }
        let member = self.cells[at].holder;
        self.cells[at].attempt(member);
        if self.config.planted_at(Plant::UnchargedRead, member) {
            read_bytes += 2 * share.bytes + 1;
            self.planted = true;
        }
        let sweep = if after_loss && self.config.planted_at(Plant::SkippedSweep, at) {
            self.planted = true;
            None
        } else {
            let objects: Vec<u8> = self.cells[at].world.objects.iter().map(|o| o.n).collect();
            // A recovery from a checkpoint that captured the workload's filled object retains that object too: the
            // cut its activation names holds the object's `Captured` row.
            let fill = self.config.shape.objects + 1;
            let filled = self.cells[at].activated_capture(tenure, fill);
            let mut eligible = 0;
            self.swept = 0;
            self.swept_whole = 0;
            let cold = self.cells[at].dropped && !self.cells[at].activated_warm(tenure);
            let mut unanswered = false;
            // `Recovered::sweep` holds the counts of a sweep over every object; a fence leaves the counts partial.
            let mut cut = false;
            let from = self.round - self.host_start;
            // A duty exit can end the sweep while the withdrawn tenure still occupies `live[at]`.
            let ended = |live: &Live<'_>| {
                (live[at].as_ref())
                    .is_some_and(|serving| serving.withdrawn && super::awaits_teardown(serving))
            };
            let mut sends: std::collections::VecDeque<(u8, bool)> =
                objects.into_iter().map(|n| (n, false)).collect();
            while let Some((n, again)) = sends.pop_front() {
                if again {
                    self.turns_while(live, (Some(at), "a window of errors"), |fleet, live| {
                        fleet.erroring(at) && !ended(live)
                    })?;
                }
                let cell = &self.cells[at];
                if cell.fenced_tenure(tenure, &cell.record_read()) || ended(live) {
                    cut = true;
                    break;
                }
                let cell = &self.cells[at];
                let captured = cell.dropped && cell.activated_capture(tenure, n);
                let counted = (n <= retained || (filled && n == fill) || captured)
                    && !cell.excludes(tenure, n);
                eligible += u32::from(counted && !again);
                let (errored, failed) = (self.cells[at].errored, self.swept_failed);
                let (before, missing) = (self.swept, self.swept_missing);
                let whole = self.swept_whole;
                self.send(live, at, n, Purpose::Sweep);
                let swept =
                    |flight: &super::Flight| flight.at == at && flight.purpose == Purpose::Sweep;
                self.turns_while(live, (None, "a GET's outcome"), |fleet, live| {
                    fleet.flights.iter().any(swept) && !ended(live)
                })?;
                // The fleet interrupts the outstanding sweep GET to model request termination when `serve::teardown`
                // closes the owner.
                if ended(live) && self.flights.iter().any(swept) {
                    let (open, kept) = std::mem::take(&mut self.flights)
                        .into_iter()
                        .partition(swept);
                    self.flights = kept;
                    for flight in open {
                        self.interrupt(flight);
                    }
                    cut = true;
                    break;
                }
                unanswered |= cold && self.swept == before && self.swept_missing == missing;
                if !counted {
                    self.stale_hit(at, n, whole, tenure);
                    if !cold {
                        self.swept = before;
                    }
                } else if self.swept == before {
                    let window = self.cells[at].errored > errored;
                    match !again && window && self.swept_failed > failed {
                        true => sends.push_back((n, true)),
                        false => self.cells[at].unserved.push((tenure, n)),
                    }
                }
            }
            let cell = &mut self.cells[at];
            cut |= cell.fenced_tenure(tenure, &cell.record_read());
            if cut {
                cell.unserved.retain(|(of, _)| *of != tenure);
            }
            // The hosts started once the fleet holds them, in whatever round that was: a fleet started before its
            // first round counts its rounds from zero.
            if !self.hosts.is_empty() {
                let shard = self.cells[at].placement.shard.get();
                (self.log.sweeps).push((shard, from, self.round - self.host_start));
            }
            (!unanswered && !cut).then_some((eligible, self.swept))
        };
        self.planted |= share.owners != self.divisor(member);
        let host = self.topology.members[member].host;
        let load = peak_bytes.max(read_bytes);
        let pass = pass_bytes;
        let charge = super::Charge {
            host,
            share,
            load,
            pass,
        };
        self.cells[at].charges.push(charge);
        self.cells[at].recoveries.push(Recovered {
            tenure,
            host,
            after_crash: lost_tenure,
            rounds,
            sweep,
            share,
            peak_bytes,
            read_bytes,
            pass_bytes,
            saturated,
        });
        self.brought_up(at, tenure, super::BringUp::Served);
        Ok(())
    }
}

/// The owner changes of stalled shard `shard`'s record inside the stall's window, which opens at the first version
/// committed once the stall began (`from`, the versions the record held then) and ends at the last version committed
/// before the stall closed (`until`, the versions the record held then), or at the history's end for a stall still
/// open. Changes of hands before or after the stall are the takeover rules' to judge.
///
/// `moved_in_stall` returns `None` when `shard` is zero, when `history_at` returns `None`, when `until` exceeds the
/// history's length, and when `from` exceeds the window's end.
pub(crate) fn moved_in_stall(
    report: &super::Report,
    (shard, from, until): (u32, usize, Option<usize>),
) -> Option<usize> {
    let versions = history_at(report, (shard as usize).checked_sub(1)?)?;
    let until = until.unwrap_or(versions.len());
    if from > until || until > versions.len() {
        return None;
    }
    let pairs = versions[..until].windows(2).skip(from.saturating_sub(1));
    let changes = pairs
        .filter(|pair| pair[0].generation == pair[1].generation && pair[0].owner != pair[1].owner);
    Some(changes.count())
}

/// The serve-first witness requires the same owner throughout `shard`'s record history and at least one
/// nominated period, each refused `Stale`, and credits each refusal from the period's own row ([`Consumed`]): the
/// shard's periods and its stale rows pair in order, and each period ran on the host of its stale row in that row's
/// round, ended `Stopped`, issued no reservation command and no write of the shard record, read a record a
/// restart's bump wrote, and consumed a nomination, addressed to its host for the shard and standing on the list of
/// addresses, whose target names the record ahead of that bump.
fn refused_stale(report: &super::Report, shard: u32) -> bool {
    use crate::failover::flip;
    use crate::failover::retire::Target;
    let log = &report.hosts;
    let periods: Vec<&Attempt> = (log.takeovers.iter())
        .filter(|attempt| attempt.shard == shard)
        .collect();
    let stale: Vec<(u64, u64)> = (log.stale_refusals.iter())
        .filter(|(.., of)| *of == shard)
        .map(|&(round, host, _)| (round, host))
        .collect();
    let versions = (shard as usize)
        .checked_sub(1)
        .and_then(|row| history_at(report, row));
    let Some(versions) = versions else {
        return false;
    };
    let kept = versions.iter().all(|v| v.owner == versions[0].owner);
    let borne = |attempt: &Attempt, (round, host): (u64, u64)| {
        let stopped = (attempt.round, attempt.host) == (round, host)
            && attempt.refused.as_deref() == Some("Stopped")
            && attempt.commands.is_empty();
        stopped
            && attempt.consumed.is_some_and(|consumed| {
                let (_, addressed, of, target) = consumed.nomination;
                let behind_bump = versions.windows(2).any(|edge| {
                    flip::bumped(&edge[0]).ok() == Some(edge[1])
                        && Target::of(&edge[0]) == target
                        && consumed.read.map(|read| Target::of(&read)) == Some(Target::of(&edge[1]))
                });
                (addressed, of) == (host, shard)
                    && log.addressed_witnesses.contains(&consumed.nomination)
                    && consumed.wrote.is_none()
                    && behind_bump
            })
    };
    kept && !stale.is_empty()
        && periods.len() == stale.len()
        && (periods.iter().zip(&stale)).all(|(attempt, row)| borne(attempt, *row))
}

/// The takeover witness checks fence timing for the stalled shard at `row`. It returns whether the takeover
/// committed in the fence's order, whether the superseded successor stayed unserved, and whether the taker restarted
/// warm.
///
/// Fence order requires exactly one ownership change to the shard record bumped by the same-host restart: the run's
/// sole committed takeover names the bumped record's standby owner and an attempt count one greater than the
/// record's. Before the committed takeover, each standby period consumed a nomination for the bumped record from
/// [`HostLog::addressed_witnesses`] and ended `Stopped` with no command and no write. The loop's release of the
/// bumped owner's attach, the fence's mark, came in or after the last wait's round, and the committed period, the
/// standby's retry at the mark, names the nomination it consumed for the bumped record, sent at or after the mark,
/// the version it read and the write it issued.
///
/// An unserved successor requires the shard to activate the bumped tenure before the taker's tenure, the fence to
/// end the bumped tenure's bring-up ([`BringUp::Fenced`](super::BringUp::Fenced)), and no
/// recovery of the shard to name the bumped tenure, so the bumped tenure admitted nothing. The taker's tenure must
/// recover on the volume the bumped record names with a sweep of that volume's whole retained set. The retained-set
/// check exempts a tenure whose bring-up the fence ended from the sweep, and the takeover witness requires a later
/// tenure to sweep the same volume's whole retained set.
///
/// A warm restart requires the taker's tenure to recover on the taker's host after a crash and sweep the volume's
/// whole retained set.
///
/// `window` is the shard's stall, as [`VolumeLog::stall_versions`](super::volumes::VolumeLog::stall_versions)
/// keeps it: the versions the record held when the stall began and, once it closed, the versions it held then. The
/// record the bump wrote and the takeover's version both stand inside it, so a bump ahead of the stall is not the
/// held restart's; versions at the bumped count may stand between the two.
fn taken_behind_bump(
    report: &super::Report,
    row: usize,
    (from, until): (usize, Option<usize>),
) -> (bool, bool, bool) {
    use crate::failover::flip;
    use crate::failover::retire::Target;
    let shard = &report.shards[row];
    let id = shard.placement.shard.get();
    let Some(versions) = history_at(report, row) else {
        return (false, false, false);
    };
    let mut changes =
        (versions.windows(2).enumerate()).filter(|(_, pair)| pair[0].owner != pair[1].owner);
    let (Some((at, pair)), None) = (changes.next(), changes.next()) else {
        return (false, false, false);
    };
    let (bump, taken) = (&pair[0], &pair[1]);
    let stall = from..until.unwrap_or(versions.len());
    // The restart's bump is the last write at or ahead of the takeover's that raised the attempt count: the whole
    // record `flip::bumped` gives for the version it read, with no member taken from the version under check.
    // Versions at the bumped count may follow it, a designation among them; the owner and the generation stand.
    let mut edges = versions[..=at].windows(2).enumerate();
    let raised = edges.rfind(|(_, edge)| edge[0].attempts != edge[1].attempts);
    let bumped = raised.is_some_and(|(read, edge)| {
        flip::bumped(&edge[0]).ok() == Some(edge[1])
            && (edge[1].generation, edge[1].owner) == (bump.generation, bump.owner)
            && stall.contains(&(read + 1))
            && stall.contains(&(at + 1))
    });
    // From the record the bump wrote through the version the takeover read, the shard names one active volume:
    // a version at the bumped count that names another is no part of the held restart's record.
    let kept = raised.is_some_and(|(read, edge)| {
        (versions[read + 1..=at].iter()).all(|version| version.active == edge[1].active)
    });
    // The takeover's write is the whole record `flip::taken_over` gives for the version ahead of it: the named
    // standby as owner, one attempt above, no standby, and every other member kept.
    let current = flip::taken_over(bump, Target::of(bump), taken.owner).ok() == Some(*taken);
    let taker = taken.owner.get();
    let target = Target::of(bump);
    let periods: Vec<&Attempt> = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.shard == id)
        .collect();
    let addressed =
        |(_, host, of, named): (u64, u64, u32, Target)| (host, of, named) == (taker, id, target);
    // A stopped period witnesses the fence's wait only where the taker consumed a listed nomination for the bumped
    // record, issued no command, and made no record write.
    let waited = |attempt: &&Attempt| {
        attempt.refused.as_deref() == Some("Stopped")
            && attempt.commands.is_empty()
            && attempt.consumed.is_some_and(|consumed| {
                addressed(consumed.nomination)
                    && consumed.nomination.0 <= attempt.round
                    && (report.hosts.addressed_witnesses).contains(&consumed.nomination)
                    && consumed
                        .read
                        .is_some_and(|read| Target::of(&read) == target)
                    && consumed.wrote.is_none()
            })
    };
    // The bumped owner's attach release, the fence's mark, sets the earliest round for the standby's retry.
    let marked = |behind: u64| {
        use crate::failover::zone_loop::plan::Step;
        (report.recon.outcomes.iter())
            .filter(|row| row.advanced() && row.round >= behind)
            .find(|row| {
                matches!(row.step, Step::ReleaseAttach { shard: of, host }
                    if (of.get(), host) == (id, bump.owner))
            })
            .map(|row| row.round)
    };
    // The last period completes the fence witness only under these conditions ([`Consumed`]): every earlier period
    // is a wait, the mark falls in or after the last wait's round, the standby sent its retry nomination for the
    // bumped record at or after the mark, the retry read `bump`, and the store acknowledged its write of `taken` as
    // committed.
    let named = periods.split_last().is_some_and(|(taking, waits)| {
        let mark = waits.last().and_then(|last| marked(last.round));
        waits.iter().all(waited)
            && taking.refused.is_none()
            && mark.is_some_and(|mark| {
                taking.consumed.is_some_and(|consumed| {
                    let sent = consumed.nomination.0;
                    addressed(consumed.nomination)
                        && mark <= sent
                        && sent <= taking.round
                        && consumed.read == Some(*bump)
                        && consumed.wrote == Some((*taken, true))
                })
            })
    });
    let committed = periods.iter().all(|attempt| attempt.host == taker);
    let successor = super::owners::tenure_at(target);
    let served = super::owners::tenure_at(Target::of(taken));
    let activated = report.activated(shard.placement.shard);
    let place = |tenure, host| (activated.iter()).position(|&row| row == (tenure, host));
    let ahead = (place(successor, bump.owner).zip(place(served, taken.owner)))
        .is_some_and(|(successor, taker)| successor < taker);
    let fenced = (report.evidence.activations.iter()).any(|(of, tenure, _, ended)| {
        *of == shard.placement.shard && *tenure == successor && *ended == super::BringUp::Fenced
    });
    let unserved = fenced && (shard.recoveries.iter()).all(|recovery| recovery.tenure != successor);
    let whole = |recovery: &super::Recovered| {
        (recovery.tenure, recovery.host) == (served, taken.owner)
            && (recovery.sweep).is_some_and(|(of, received)| of > 0 && of == received)
    };
    let swept = kept && taken.active == bump.active && shard.recoveries.iter().any(whole);
    let warm = (shard.recoveries.iter()).any(|recovery| whole(recovery) && recovery.after_crash);
    (
        bumped && kept && current && named && committed,
        ahead && unserved && swept,
        warm,
    )
}
